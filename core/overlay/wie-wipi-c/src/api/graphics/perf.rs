//! WIPI-C 绘图优化：每次绘图只搬运实际用到的行和图片区域，不再整块复制。
//! 思路来自 ParkJeongseop/wie 的 aa598f66、b370ecbf，按 0.3.9 的结构重写。
//! 画出来的结果必须和原来逐字节一致（见本文件末尾的测试）。

use alloc::{borrow::Cow, boxed::Box, vec, vec::Vec};

use bytemuck::{Pod, cast_slice_mut};

use wipi_types::wipic::WIPICFramebuffer;

use wie_backend::canvas::{
    ArgbPixel, Clip, Color, Image, ImageBuffer, ImageBufferCanvas, PixelType, Rasterizer, Rgb565Pixel, VecImageBuffer,
};
use wie_util::Result;

use super::{FrameBuffer, PixelOperation, image_buffer};
use crate::context::WIPICContext;

/// 对外仍是整张画面的大小，实际只持有从 `top` 开始的若干行，绘图坐标因此不用改。
struct RowWindow<T: PixelType> {
    height: u32,
    top: i32,
    rows: VecImageBuffer<T>,
}

impl<T: PixelType + 'static> RowWindow<T> {
    fn holds(&self, y: i32) -> bool {
        y >= self.top && ((y - self.top) as u32) < self.rows.height()
    }
}

impl<T: PixelType + 'static> Image for RowWindow<T> {
    fn width(&self) -> u32 {
        self.rows.width()
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn bytes_per_pixel(&self) -> u32 {
        self.rows.bytes_per_pixel()
    }

    fn get_pixel(&self, x: i32, y: i32) -> Color {
        if self.holds(y) {
            self.rows.get_pixel(x, y - self.top)
        } else {
            Color { a: 0, r: 0, g: 0, b: 0 }
        }
    }

    fn get_pixels(&self, x: i32, y: i32, count: u32) -> Vec<Color> {
        if self.holds(y) {
            self.rows.get_pixels(x, y - self.top, count)
        } else {
            vec![Color { a: 0, r: 0, g: 0, b: 0 }; count as usize]
        }
    }

    /// 只含持有的行，用于写回。
    fn raw(&self) -> Cow<'_, [u8]> {
        self.rows.raw()
    }

    fn colors(&self) -> Vec<Color> {
        self.rows.colors()
    }
}

impl<T: PixelType + 'static> ImageBuffer for RowWindow<T> {
    fn put_pixel(&mut self, x: i32, y: i32, color: Color) {
        self.rows.put_pixel(x, y.saturating_sub(self.top), color)
    }

    fn put_pixels(&mut self, x: i32, y: i32, width: u32, colors: &[Color]) {
        self.rows.put_pixels(x, y.saturating_sub(self.top), width, colors)
    }

    fn xor_pixel(&mut self, x: i32, y: i32, color: Color) {
        self.rows.xor_pixel(x, y.saturating_sub(self.top), color)
    }
}

fn read_vec<T: Pod>(context: &dyn WIPICContext, address: u32, count: usize) -> Result<Vec<T>> {
    let mut data = vec![T::zeroed(); count];
    context.read_bytes(address, cast_slice_mut(&mut data))?;
    Ok(data)
}

#[allow(clippy::too_many_arguments)]
fn draw_window<T: PixelType + 'static>(
    context: &mut dyn WIPICContext,
    framebuffer: &WIPICFramebuffer,
    top: u32,
    count: u32,
    draw: impl FnOnce(&mut dyn Rasterizer),
) -> Result<()> {
    let stride = framebuffer.width * size_of::<T::DataType>() as u32;
    let address = context.data_ptr(framebuffer.buf)? + stride * top;
    let pixels = read_vec::<T::DataType>(context, address, (framebuffer.width * count) as usize)?;
    let mut canvas = ImageBufferCanvas::new(RowWindow::<T> {
        height: framebuffer.height,
        top: top as i32,
        rows: VecImageBuffer::from_raw(framebuffer.width, count, pixels),
    });
    draw(&mut canvas);
    context.write_bytes(address, &wie_backend::canvas::Canvas::image(&canvas).raw())?;
    Ok(())
}

impl FrameBuffer {
    /// 与 [`FrameBuffer::draw`] 相同，但调用方保证只画在 `y..y + height` 行内。
    pub async fn draw_rows(
        &self,
        context: &mut dyn WIPICContext,
        operation: impl Into<PixelOperation>,
        (y, height): (i32, u32),
        clip: Clip,
        draw: impl FnOnce(&mut dyn Rasterizer),
    ) -> Result<()> {
        let operation = operation.into();
        // XOR/透明度/自定义像素运算本来就是逐像素读写，保持原路径
        if !matches!(operation, PixelOperation::Alpha(255)) || !matches!(self.0.bpp, 16 | 32) {
            return self.draw(context, operation, draw).await;
        }

        let top = i64::from(y).max(i64::from(clip.y)).max(0);
        let bottom = (i64::from(y) + i64::from(height))
            .min(i64::from(clip.y) + i64::from(clip.height))
            .min(i64::from(self.0.height));
        if top >= bottom {
            return Ok(());
        }

        let (top, count) = (top as u32, (bottom - top) as u32);
        // 超大尺寸交给原路径报错
        if u64::from(self.0.width) * u64::from(self.0.height) * u64::from(self.0.bpp / 8) > 0x1000_0000 {
            return self.draw(context, operation, draw).await;
        }
        match self.0.bpp {
            16 => draw_window::<Rgb565Pixel>(context, &self.0, top, count, draw),
            _ => draw_window::<ArgbPixel>(context, &self.0, top, count, draw),
        }
    }
}

/// 要画的图片区域，以及它对应的新源坐标。
pub struct ImageRegion {
    pub image: Box<dyn Image>,
    pub x: i32,
    pub y: i32,
}

fn read_region<T: Pod>(context: &dyn WIPICContext, base: u32, stride: u32, rect: (u32, u32, u32, u32)) -> Result<Vec<T>> {
    let (left, top, width, height) = rect;
    let pixel = size_of::<T>() as u32;
    let mut data = vec![T::zeroed(); (width * height) as usize];
    for (row, line) in data.chunks_exact_mut(width as usize).enumerate() {
        context.read_bytes(base + (top + row as u32) * stride + left * pixel, cast_slice_mut(line))?;
    }
    Ok(data)
}

/// 只读取 `(sx, sy, width, height)` 与图片相交的部分。图片布局不常见、或使用特殊像素运算时读整张。
/// 返回 `None` 表示没有可画的像素。
pub fn image_region(
    context: &mut dyn WIPICContext,
    img: WIPICFramebuffer,
    mask: WIPICFramebuffer,
    (sx, sy): (i32, i32),
    (width, height): (u32, u32),
    operation: &PixelOperation,
) -> Result<Option<ImageRegion>> {
    let masked = mask.buf.0 != 0;
    let regular = matches!(img.bpp, 16 | 32)
        && u64::from(img.width) * u64::from(img.height) <= 0x0400_0000
        && (!masked || (mask.width == img.width && mask.bpl == img.width && mask.height >= img.height));
    if !matches!(operation, PixelOperation::Alpha(255)) || !regular {
        return Ok(Some(ImageRegion {
            image: image_buffer(context, img, mask)?,
            x: sx,
            y: sy,
        }));
    }

    let left = i64::from(sx).max(0);
    let top = i64::from(sy).max(0);
    let right = (i64::from(sx) + i64::from(width)).min(i64::from(img.width));
    let bottom = (i64::from(sy) + i64::from(height)).min(i64::from(img.height));
    if left >= right || top >= bottom {
        return Ok(None);
    }
    let rect = (left as u32, top as u32, (right - left) as u32, (bottom - top) as u32);

    let base = context.data_ptr(img.buf)?;
    let stride = img.width * (img.bpp / 8);
    let pixels: Box<dyn Image> = if img.bpp == 16 {
        Box::new(VecImageBuffer::<Rgb565Pixel>::from_raw(rect.2, rect.3, read_region(context, base, stride, rect)?))
    } else {
        Box::new(VecImageBuffer::<ArgbPixel>::from_raw(rect.2, rect.3, read_region(context, base, stride, rect)?))
    };
    let image = if masked {
        let base = context.data_ptr(mask.buf)?;
        let alpha = read_region::<u8>(context, base, mask.bpl, rect)?;
        let colors = pixels
            .colors()
            .into_iter()
            .zip(alpha)
            .map(|(mut color, alpha)| {
                color.a = alpha;
                ArgbPixel::from_color(color)
            })
            .collect();
        Box::new(VecImageBuffer::<ArgbPixel>::from_raw(rect.2, rect.3, colors))
    } else {
        pixels
    };

    Ok(Some(ImageRegion {
        image,
        x: (i64::from(sx) - left) as i32,
        y: (i64::from(sy) - top) as i32,
    }))
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use wie_backend::canvas::{Clip, Color, Rasterizer};
    use wie_util::{ByteRead, ByteWrite, Result};

    use super::*;
    use crate::test_context::TestContext;

    struct Random(u64);

    impl Random {
        fn next(&mut self, low: i32, high: i32) -> i32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            low + (self.0 % (high - low) as u64) as i32
        }
    }

    fn snapshot(context: &TestContext, framebuffer: &FrameBuffer) -> Vec<u8> {
        let mut data = vec![0; (framebuffer.0.width * framebuffer.0.height * framebuffer.0.bpp / 8) as usize];
        context.read_bytes(context.data_ptr(framebuffer.0.buf).unwrap(), &mut data).unwrap();
        data
    }

    fn fill(context: &mut TestContext, framebuffer: &FrameBuffer, random: &mut Random) -> Vec<u8> {
        let size = framebuffer.0.width * framebuffer.0.height * framebuffer.0.bpp / 8;
        let data = (0..size).map(|_| random.next(0, 256) as u8).collect::<Vec<_>>();
        context.write_bytes(context.data_ptr(framebuffer.0.buf).unwrap(), &data).unwrap();
        data
    }

    #[futures_test::test]
    async fn partial_draws_match_full_draws() -> Result<()> {
        let mut context = TestContext::new();
        let mut random = Random(0x1234_5678_9abc_def1);
        for bpp in [16, 32] {
            let target = FrameBuffer::new(&mut context, 23, 17, bpp)?;
            let source = FrameBuffer::new(&mut context, 13, 11, bpp)?;
            let mask = FrameBuffer::new(&mut context, 13, 11, 8)?;
            fill(&mut context, &source, &mut random);
            fill(&mut context, &mask, &mut random);

            for round in 0..1500 {
                let before = fill(&mut context, &target, &mut random);
                let (x, y) = (random.next(-30, 30), random.next(-30, 30));
                let (w, h) = (random.next(1, 30) as u32, random.next(1, 30) as u32);
                let (sx, sy) = (random.next(-15, 15), random.next(-15, 15));
                let (x2, y2) = (random.next(-30, 30), random.next(-30, 30));
                let clip = Clip {
                    x: random.next(-5, 20),
                    y: random.next(-5, 15),
                    width: random.next(0, 30) as u32,
                    height: random.next(0, 30) as u32,
                };
                let color = Color {
                    a: 255,
                    r: random.next(0, 256) as u8,
                    g: random.next(0, 256) as u8,
                    b: random.next(0, 256) as u8,
                };
                let used_mask = if round % 2 == 0 { mask.0 } else { FrameBuffer::empty().0 };
                let kind = round % 5;
                let rows = match kind {
                    0 => (y, 1),
                    1 | 3 => (y, h),
                    2 => (y, h.saturating_add(1)),
                    _ => (y.min(y2), (y.max(y2) - y.min(y2)) as u32 + 1),
                };
                let full = image_buffer(&mut context, source.0, used_mask)?;
                let paint = |canvas: &mut dyn Rasterizer, image: &dyn Image, sx: i32, sy: i32| match kind {
                    0 => canvas.put_pixel(x, y, color, clip),
                    1 => canvas.fill_rect(x, y, w, h, color, clip),
                    2 => canvas.draw_rect(x, y, w, h, color, clip),
                    3 => canvas.draw(x, y, w, h, image, sx, sy, clip),
                    _ => canvas.draw_line(x, y, x2, y2, color, clip),
                };

                target.draw(&mut context, PixelOperation::Alpha(255), |canvas| paint(canvas, &*full, sx, sy)).await?;
                let expected = snapshot(&context, &target);

                context.write_bytes(context.data_ptr(target.0.buf)?, &before)?;
                let region = image_region(&mut context, source.0, used_mask, (sx, sy), (w, h), &PixelOperation::Alpha(255))?;
                match (kind, region) {
                    (3, None) => {}
                    (3, Some(region)) => {
                        target
                            .draw_rows(&mut context, PixelOperation::Alpha(255), rows, clip, |canvas| {
                                paint(canvas, &*region.image, region.x, region.y)
                            })
                            .await?
                    }
                    _ => {
                        target
                            .draw_rows(&mut context, PixelOperation::Alpha(255), rows, clip, |canvas| paint(canvas, &*full, sx, sy))
                            .await?
                    }
                }
                assert_eq!(snapshot(&context, &target), expected, "bpp {bpp} round {round} kind {kind}");
            }
        }
        Ok(())
    }
}
