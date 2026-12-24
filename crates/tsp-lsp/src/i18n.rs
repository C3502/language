#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    En,
    Zh,
}

impl Locale {
    pub fn from_lsp_locale(locale: Option<&str>) -> Locale {
        match locale {
            Some(value) if value.to_ascii_lowercase().starts_with("zh") => Locale::Zh,
            _ => Locale::En,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Locale;

    #[test]
    fn recognizes_chinese_lsp_locales_case_insensitively() {
        for locale in ["zh", "zh-cn", "zh-CN", "zh-tw", "zh-Hant", "ZH-hans"] {
            assert_eq!(
                Locale::from_lsp_locale(Some(locale)),
                Locale::Zh,
                "expected Chinese for `{locale}`"
            );
        }
    }

    #[test]
    fn defaults_to_english_for_other_or_missing_locales() {
        assert_eq!(Locale::default(), Locale::En);
        for locale in [None, Some("en"), Some("en-US"), Some("ja-JP"), Some("")] {
            assert_eq!(
                Locale::from_lsp_locale(locale),
                Locale::En,
                "expected English for `{locale:?}`"
            );
        }
    }
}
