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
    Glyph,
    Width,
}

struct JavaText {
    graphics: (String, String),
    methods: Vec<(String, Kind)>,
}

fn parse(rules: &str) -> Option<JavaText> {
    let mut hook = JavaText { graphics: Default::default(), methods: Vec::new() };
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
            _ => {}
        }
    }
    (!hook.methods.is_empty()).then_some(hook)
}

/// 游戏字库里没有的字（汉字、全角标点等）
fn foreign(c: u16) -> bool {
    c >= 0x2000 && !(0x3130..=0x318f).contains(&c) && !(0xac00..=0xd7a3).contains(&c)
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
            Some(Kind::Text) => {
                for arg in args.iter_mut() {
                    let JavaValue::Object(Some(object)) = arg else { continue };
                    if object.class_definition().name() != "java/lang/String" {
                        continue;
                    }
                    let text = JavaLangString::to_rust_string(jvm, object).await?;
                    if !text.chars().any(|c| ('가'..='힣').contains(&c)) {
                        continue;
                    }
                    if let Some((translated, _)) = canvas::hook_translation(&text) {
                        *arg = JavaValue::Object(Some(JavaLangString::from_rust_string(jvm, &translated).await?));
                    }
                }
            }
            Some(Kind::Width) => {
                if let Some(JavaValue::Char(c)) = args.first_mut()
                    && foreign(*c)
                {
                    *c = '가' as u16;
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
