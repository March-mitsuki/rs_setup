/// The text the window and the ready-made pages show.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Strings {
    pub back: &'static str,
    pub next: &'static str,
    pub cancel: &'static str,
    pub finish: &'static str,
    pub retry: &'static str,
    pub later: &'static str,
    pub welcome: &'static str,
    pub installing: &'static str,
    pub blocked: &'static str,
    pub succeeded: &'static str,
    pub failed: &'static str,
}

impl Strings {
    pub const EN: Self = Self {
        back: "Back",
        next: "Next",
        cancel: "Cancel",
        finish: "Finish",
        retry: "Retry",
        later: "Later",
        welcome: "Click Next to install.",
        installing: "Installing…",
        blocked: "This file is in use. Close the program using it, then retry.",
        succeeded: "Installation complete.",
        failed: "Installation failed.",
    };

    pub const ZH: Self = Self {
        back: "上一步",
        next: "下一步",
        cancel: "取消",
        finish: "完成",
        retry: "重试",
        later: "稍后处理",
        welcome: "点击“下一步”开始安装。",
        installing: "正在安装…",
        blocked: "文件正在使用中。请关闭占用它的程序，然后重试。",
        succeeded: "安装完成。",
        failed: "安装失败。",
    };

    pub const JA: Self = Self {
        back: "戻る",
        next: "次へ",
        cancel: "キャンセル",
        finish: "完了",
        retry: "再試行",
        later: "後で",
        welcome: "「次へ」をクリックするとインストールを開始します。",
        installing: "インストールしています…",
        blocked: "ファイルが使用中です。使用中のプログラムを終了してから、再試行してください。",
        succeeded: "インストールが完了しました。",
        failed: "インストールに失敗しました。",
    };

    /// The system's language, or English if it is not available.
    pub fn system() -> Self {
        Self::for_locale(&sys_locale::get_locale().unwrap_or_default())
    }

    /// Picks by language tag, such as `zh-Hans-CN`.
    pub fn for_locale(locale: &str) -> Self {
        match locale.split(['-', '_']).next() {
            Some("zh") => Self::ZH,
            Some("ja") => Self::JA,
            _ => Self::EN,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_by_language() {
        assert_eq!(Strings::for_locale("zh-Hans-CN"), Strings::ZH);
        assert_eq!(Strings::for_locale("ja_JP"), Strings::JA);
        assert_eq!(Strings::for_locale("fr-FR"), Strings::EN);
        assert_eq!(Strings::for_locale(""), Strings::EN);
    }
}
