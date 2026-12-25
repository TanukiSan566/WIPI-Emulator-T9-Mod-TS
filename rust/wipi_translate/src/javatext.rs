//! 自带字库画字的 Java 游戏（SKT/MIDP）的换字：系统 drawString 不会被调用，所以拦游戏自己的画字方法。
//! 拦哪些方法写在游戏规则 `_Code.txt` 的 `[java]` 段里：
//! `graphics = 类.字段`（游戏保存 Graphics 的静态字段）、`text = 方法`（韩文 String 参数换成译文）、
//! `glyph = 方法(CIII)V`（字, x, y, 颜色；汉字改用模拟器字体画）、`width = 方法(C)I`（汉字按 `가` 的宽度算）。

use std::sync::Arc;

use jvm::{CallHook, ClassInstance, HookAction, JavaValue, Jvm, Result, runtime::JavaLangString};
use wie_backend::canvas;

#[derive(Clone, Copy)]
enum Kind {
    Text,
    /// 同 `Text`，但游戏逐字排版时把汉字当半角：每个汉字后补两个空格
    Paged,
    Glyph,
    Width,
    Draw,
}

struct JavaText {
    graphics: (String, String),
    methods: Vec<(String, Kind)>,
    /// `draw` 方法所在对象里存颜色的 int 字段
    color: (String, String),
}

fn parse(rules: &str) -> Option<JavaText> {
    let mut hook = JavaText { graphics: Default::default(), methods: Vec::new(), color: Default::default() };
    let mut inside = false;
    for line in rules.lines().map(|l| l.split('#').next().unwrap_or("").trim()) {
        if line.starts_with('[') {
            inside = line == "[java]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| inside) else { continue };
        let value = value.trim();
        match key.trim() {
            "graphics" => {
                let (c, f) = value.split_once('.')?;
                hook.graphics = (c.into(), f.into());
            }
            "text" => hook.methods.push((value.into(), Kind::Text)),
            "glyph" => hook.methods.push((value.into(), Kind::Glyph)),
            "width" => hook.methods.push((value.into(), Kind::Width)),
            "dialog" => hook.methods.push((value.into(), Kind::Paged)),
            "draw" => hook.methods.push((value.into(), Kind::Draw)),
            "color" => {
                let (c, f) = value.split_once('.')?;
                hook.color = (c.into(), f.into());
            }
            _ => {}
        }
    }
    (!hook.methods.is_empty()).then_some(hook)
}

/// 游戏字库里没有的字（汉字、全角标点等）
fn foreign(c: u16) -> bool {
    c >= 0x2000 && !(0x3130..=0x318f).contains(&c) && !(0xac00..=0xd7a3).contains(&c)
}

/// 游戏按半角排版汉字（实测汉字前进 6 像素、空格 3 像素）：每个汉字后补两个空格，凑成 12 像素
fn pad_wide(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        out.push(c);
        if u16::try_from(u32::from(c)).is_ok_and(foreign) {
            out.push_str("  ");
        }
    }
    out
}

impl JavaText {
    fn kind(&self, class: &str, name: &str, descriptor: &str) -> Option<Kind> {
        let full = format!("{class}.{name}{descriptor}");
        self.methods.iter().find(|(m, _)| *m == full).map(|(_, k)| *k)
    }
}

#[async_trait::async_trait]
impl CallHook for JavaText {
    fn wants(&self, class: &str, name: &str, descriptor: &str) -> bool {
        self.kind(class, name, descriptor).is_some()
    }

    async fn call(&self, jvm: &Jvm, class: &str, name: &str, descriptor: &str, mut args: Box<[JavaValue]>) -> Result<HookAction> {
        match self.kind(class, name, descriptor) {
            Some(kind @ (Kind::Text | Kind::Paged)) => {
                for arg in args.iter_mut() {
                    let JavaValue::Object(Some(object)) = arg else { continue };
                    if object.class_definition().name() != "java/lang/String" {
                        continue;
                    }
                    let text = JavaLangString::to_rust_string(jvm, object).await?;
                    if !text.chars().any(|c| ('가'..='힣').contains(&c)) {
                        continue;
                    }
                    if let Some((mut translated, _)) = canvas::hook_translation(&text) {
                        if matches!(kind, Kind::Paged) {
                            translated = pad_wide(&translated);
                        }
                        *arg = JavaValue::Object(Some(JavaLangString::from_rust_string(jvm, &translated).await?));
                    }
                }
            }
            Some(Kind::Width) => {
                for arg in args.iter_mut() {
                    match arg {
                        JavaValue::Char(c) if foreign(*c) => *c = '가' as u16,
                        // 量整串宽度的方法 (String)I：游戏字库里没有的字按 `가` 算
                        JavaValue::Object(Some(object)) if object.class_definition().name() == "java/lang/String" => {
                            let text = JavaLangString::to_rust_string(jvm, object).await?;
                            if text.encode_utf16().any(foreign) {
                                let wide: String = text.encode_utf16().map(|c| if foreign(c) { '가' } else { char::from_u32(c.into()).unwrap_or(' ') }).collect();
                                *arg = JavaValue::Object(Some(JavaLangString::from_rust_string(jvm, &wide).await?));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some(Kind::Glyph) => {
                if let [JavaValue::Char(c), JavaValue::Int(x), JavaValue::Int(y), JavaValue::Int(color)] = &args[..]
                    && foreign(*c)
                {
                    let (c, x, y, color) = (*c, *x, *y, *color);
                    let graphics: Arc<dyn ClassInstance> =
                        jvm.get_static_field(&self.graphics.0, &self.graphics.1, "Ljavax/microedition/lcdui/Graphics;").await?;
                    let string = JavaLangString::from_utf16(jvm, vec![c]).await?;
                    let class = "javax/microedition/lcdui/Graphics";
                    let _: () = jvm.invoke_virtual(&graphics, class, "setColor", "(I)V", (color,)).await?;
                    // anchor 20 = TOP | LEFT
                    let _: () = jvm.invoke_virtual(&graphics, class, "drawString", "(Ljava/lang/String;III)V", (string, x, y, 20)).await?;
                    return Ok(HookAction::Skip);
                }
            }
            // 整串画字方法 (this, String, x, y)：译文里有游戏字库没有的字时，整串改用模拟器字体画
            Some(Kind::Draw) => {
                if let [JavaValue::Object(Some(this)), JavaValue::Object(Some(text)), JavaValue::Int(x), JavaValue::Int(y)] = &args[..] {
                    let (this, x, y) = (this.clone(), *x, *y);
                    let original = JavaLangString::to_rust_string(jvm, text).await?;
                    let hit = original.chars().any(|c| ('가'..='힣').contains(&c)).then(|| canvas::hook_translation(&original)).flatten();
                    let translated = match hit {
                        Some((translated, _)) => translated,
                        None => original.clone(),
                    };
                    if translated.encode_utf16().any(foreign) {
                        let graphics: Arc<dyn ClassInstance> =
                            jvm.get_static_field(&self.graphics.0, &self.graphics.1, "Ljavax/microedition/lcdui/Graphics;").await?;
                        let string = JavaLangString::from_rust_string(jvm, &translated).await?;
                        let class = "javax/microedition/lcdui/Graphics";
                        // 没写 `color` 时沿用游戏刚设好的画笔颜色
                        if !self.color.1.is_empty() {
                            let color: i32 = jvm.get_field(&this, &self.color.0, &self.color.1, "I").await?;
                            let _: () = jvm.invoke_virtual(&graphics, class, "setColor", "(I)V", (color,)).await?;
                        }
                        // anchor 20 = TOP | LEFT
                        let _: () = jvm.invoke_virtual(&graphics, class, "drawString", "(Ljava/lang/String;III)V", (string, x, y, 20)).await?;
                        return Ok(HookAction::Skip);
                    }
                    if translated != original {
                        args[1] = JavaValue::Object(Some(JavaLangString::from_rust_string(jvm, &translated).await?));
                    }
                }
            }
            None => {}
        }
        Ok(HookAction::Run(args))
    }
}

/// 按当前游戏规则装上或卸下
pub fn install() {
    let rules = canvas::GAME_PROFILE.lock().clone();
    tracing::info!("java text rules: {}", parse(&rules).map_or(0, |h| h.methods.len()));
    jvm::set_call_hook(parse(&rules).map(|h| Arc::new(h) as Arc<dyn CallHook>));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wide_foreign_characters_are_padded() {
        assert_eq!(pad_wide("好A。"), "好  A。  ");
        assert_eq!(pad_wide("Hi 가"), "Hi 가");
    }

    #[test]
    fn draw_and_dialog_rules_parse() {
        let h = parse("[java]\ngraphics = f.T\ndialog = f.a(I)V\ndraw = f.b(Ljava/lang/String;II)V\n").unwrap();
        assert_eq!(h.methods.len(), 2);
        assert!(h.color.1.is_empty());
    }
}
