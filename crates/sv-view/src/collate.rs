use std::cmp::Ordering;

#[cfg(target_arch = "wasm32")]
pub fn locale_compare(a: &str, b: &str, english: bool) -> Ordering {
    let locales = js_sys::Array::new();
    if english {
        locales.push(&"en".into());
    }
    let result = js_sys::JsString::from(a).locale_compare(b, &locales, &js_sys::Object::new());
    result.cmp(&0)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn locale_compare(a: &str, b: &str, _english: bool) -> Ordering {
    use unicode_normalization::char::is_combining_mark;
    use unicode_normalization::UnicodeNormalization;
    const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    fn keys(value: &str) -> (Vec<(u8, u32)>, Vec<u32>, Vec<u8>) {
        let mut primary = Vec::new();
        let mut secondary = Vec::new();
        let mut tertiary = Vec::new();
        for c in value.nfd() {
            if is_combining_mark(c) {
                secondary.push(c as u32);
                continue;
            }
            let lower = c.to_lowercase().next().unwrap_or(c);
            let class = if c.is_whitespace() {
                (0, c as u32)
            } else if let Some(index) = PUNCTUATION.find(c) {
                (1, index as u32)
            } else if c.is_alphanumeric() {
                if c.is_numeric() {
                    (3, lower as u32)
                } else {
                    (4, lower as u32)
                }
            } else {
                (2, c as u32)
            };
            primary.push(class);
            secondary.push(0);
            tertiary.push(u8::from(c != lower));
        }
        (primary, secondary, tertiary)
    }
    let (pa, sa, ta) = keys(a);
    let (pb, sb, tb) = keys(b);
    pa.cmp(&pb).then(sa.cmp(&sb)).then(ta.cmp(&tb))
}
