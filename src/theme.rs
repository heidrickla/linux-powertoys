use crate::common::*;
use gtk::{gdk, prelude::*};

const BASE: &str = include_str!("style.css");
const DARK: &str = r#"
@define-color base #11161e;
@define-color rail #151b25;
@define-color panel #1a2230;
@define-color line #2f3a4a;
@define-color entry #101722;
@define-color control #253041;
@define-color hover #314055;
@define-color selected #1c3843;
@define-color accent #76e1d4;
@define-color onaccent #0e2b30;
@define-color bright #a2f4e4;
@define-color good #80e1b1;
@define-color warning #ffbf82;
@define-color ink #f3f6ff;
@define-color normal #c8d2e1;
@define-color subtle #a2b2c8;
@define-color toast #e3edf8;
@define-color toastink #142032;
@define-color canvas #111a27;
@define-color canvasline #354258;
@define-color hilite #316e9b;
"#;
const LIGHT: &str = r#"
@define-color base #f6f8fb;
@define-color rail #eef2f7;
@define-color panel #ffffff;
@define-color line #d2dbe5;
@define-color entry #fbfdff;
@define-color control #e6edf4;
@define-color hover #d9e4ef;
@define-color selected #d5eee9;
@define-color accent #086b68;
@define-color onaccent #ffffff;
@define-color bright #075a60;
@define-color good #137356;
@define-color warning #8e4607;
@define-color ink #132334;
@define-color normal #2a4158;
@define-color subtle #506379;
@define-color toast #182b40;
@define-color toastink #f5f8ff;
@define-color canvas #131d2c;
@define-color canvasline #354258;
@define-color hilite #24608d;
"#;

pub struct Theme {
    css: gtk::CssProvider,
    light: std::cell::Cell<bool>,
}

impl Theme {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.connect_parsing_error(|_, section, e| eprintln!("Theme {} {e}", section));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().expect("GTK display"),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let value = Self {
            css,
            light: Default::default(),
        };
        value.set(
            crate::layout::read_json::<bool>(&config("light.json"))
                .unwrap_or_default()
                .unwrap_or(false),
        );
        value
    }
    fn set(&self, light: bool) {
        self.light.set(light);
        self.css
            .load_from_string(&format!("{}\n{BASE}", if light { LIGHT } else { DARK }));
    }
    pub fn toggle(&self, b: &gtk::Button, notice: &Notice) {
        let light = !self.light.get();
        if let Err(e) = crate::layout::save_json(&config("light.json"), &light) {
            notice.show(format!("Could not save theme. {e}"));
            return;
        }
        self.set(light);
        self.update(b);
    }
    pub fn update(&self, b: &gtk::Button) {
        let (name, tip) = if self.light.get() {
            ("weather-clear-night", "Use dark theme")
        } else {
            ("display-brightness", "Use light theme")
        };
        b.set_child(Some(&icon(name, 17)));
        b.set_tooltip_text(Some(tip));
        b.update_property(&[gtk::accessible::Property::Label(tip)]);
    }
}
