/// The text the window and the ready-made pages show. `{}` stands for the
/// version that is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Strings {
    pub back: &'static str,
    pub next: &'static str,
    pub cancel: &'static str,
    pub finish: &'static str,
    pub retry: &'static str,
    pub browse: &'static str,
    pub install: &'static str,
    pub upgrade: &'static str,
    pub repair: &'static str,
    pub modify: &'static str,
    pub uninstall: &'static str,
    pub welcome: &'static str,
    pub location: &'static str,
    pub location_hint: &'static str,
    pub location_fixed: &'static str,
    pub start_menu_shortcut: &'static str,
    pub desktop_shortcut: &'static str,
    pub ready_to_install: &'static str,
    pub ready_to_upgrade: &'static str,
    pub ready_to_repair: &'static str,
    pub ready_to_modify: &'static str,
    pub ready_to_downgrade: &'static str,
    pub ready_to_uninstall: &'static str,
    pub unknown_directory: &'static str,
    pub replace_unknown: &'static str,
    pub downgrade: &'static str,
    pub allow_downgrade: &'static str,
    pub installing: &'static str,
    pub uninstalling: &'static str,
    pub blocked: &'static str,
    pub succeeded: &'static str,
    pub uninstalled: &'static str,
    pub cancelled: &'static str,
    pub failed: &'static str,
    pub uninstall_failed: &'static str,
    pub launch: &'static str,
}

impl Strings {
    pub const EN: Self = Self {
        back: "Back",
        next: "Next",
        cancel: "Cancel",
        finish: "Finish",
        retry: "Retry",
        browse: "Browse…",
        install: "Install",
        upgrade: "Upgrade",
        repair: "Repair",
        modify: "Change",
        uninstall: "Uninstall",
        welcome: "Click Next to continue.",
        location: "Location",
        location_hint: "A folder for the app will be created inside this one.",
        location_fixed: "The app is already installed here and stays where it is.",
        start_menu_shortcut: "Start menu shortcut",
        desktop_shortcut: "Desktop shortcut",
        ready_to_install: "Ready to install into:",
        ready_to_upgrade: "Version {} will be upgraded:",
        ready_to_repair: "This version is already installed and will be repaired:",
        ready_to_modify: "The installed components will be changed:",
        ready_to_downgrade: "Version {} will be replaced with this older one:",
        ready_to_uninstall: "The app and everything in its folder will be deleted.",
        unknown_directory: "This folder already exists and is not empty.",
        replace_unknown: "Delete everything in it",
        downgrade: "The newer version {} is installed.",
        allow_downgrade: "Install the older version anyway",
        installing: "Installing…",
        uninstalling: "Uninstalling…",
        blocked: "The app is running or its files are in use. Close it, then retry.",
        succeeded: "Installation complete.",
        uninstalled: "The app was uninstalled.",
        cancelled: "Cancelled. Nothing was changed.",
        failed: "Installation failed. Nothing was changed.",
        uninstall_failed: "Uninstalling failed. Nothing was changed.",
        launch: "Start the app",
    };

    pub const ZH: Self = Self {
        back: "上一步",
        next: "下一步",
        cancel: "取消",
        finish: "完成",
        retry: "重试",
        browse: "浏览…",
        install: "安装",
        upgrade: "升级",
        repair: "修复",
        modify: "更改",
        uninstall: "卸载",
        welcome: "点击“下一步”继续。",
        location: "安装位置",
        location_hint: "会在这个文件夹里为应用新建一个文件夹。",
        location_fixed: "应用已经安装在这里，位置保持不变。",
        start_menu_shortcut: "开始菜单快捷方式",
        desktop_shortcut: "桌面快捷方式",
        ready_to_install: "将安装到：",
        ready_to_upgrade: "将升级已安装的 {} 版：",
        ready_to_repair: "已安装此版本，将进行修复：",
        ready_to_modify: "将更改已安装的组件：",
        ready_to_downgrade: "将用此旧版本替换 {} 版：",
        ready_to_uninstall: "将删除应用及其文件夹里的所有内容。",
        unknown_directory: "这个文件夹已经存在，而且不是空的。",
        replace_unknown: "删除里面的所有内容",
        downgrade: "已安装更新的 {} 版。",
        allow_downgrade: "仍然安装旧版本",
        installing: "正在安装…",
        uninstalling: "正在卸载…",
        blocked: "应用正在运行，或者它的文件正在使用中。请先关闭，然后重试。",
        succeeded: "安装完成。",
        uninstalled: "应用已卸载。",
        cancelled: "已取消，没有做任何更改。",
        failed: "安装失败，没有做任何更改。",
        uninstall_failed: "卸载失败，没有做任何更改。",
        launch: "启动应用",
    };

    pub const JA: Self = Self {
        back: "戻る",
        next: "次へ",
        cancel: "キャンセル",
        finish: "完了",
        retry: "再試行",
        browse: "参照…",
        install: "インストール",
        upgrade: "アップグレード",
        repair: "修復",
        modify: "変更",
        uninstall: "アンインストール",
        welcome: "「次へ」をクリックして続行してください。",
        location: "インストール先",
        location_hint: "このフォルダーの中にアプリ用のフォルダーを作成します。",
        location_fixed: "アプリはすでにここにインストールされています。場所は変わりません。",
        start_menu_shortcut: "スタートメニューのショートカット",
        desktop_shortcut: "デスクトップのショートカット",
        ready_to_install: "次の場所にインストールします：",
        ready_to_upgrade: "インストール済みのバージョン {} をアップグレードします：",
        ready_to_repair: "このバージョンはインストール済みです。修復します：",
        ready_to_modify: "インストール済みのコンポーネントを変更します：",
        ready_to_downgrade: "バージョン {} をこの古いバージョンに置き換えます：",
        ready_to_uninstall: "アプリと、そのフォルダー内のすべてを削除します。",
        unknown_directory: "このフォルダーはすでに存在し、空ではありません。",
        replace_unknown: "中身をすべて削除する",
        downgrade: "より新しいバージョン {} がインストールされています。",
        allow_downgrade: "古いバージョンをインストールする",
        installing: "インストールしています…",
        uninstalling: "アンインストールしています…",
        blocked: "アプリが実行中か、ファイルが使用中です。終了してから、再試行してください。",
        succeeded: "インストールが完了しました。",
        uninstalled: "アプリをアンインストールしました。",
        cancelled: "キャンセルしました。変更はありません。",
        failed: "インストールに失敗しました。変更はありません。",
        uninstall_failed: "アンインストールに失敗しました。変更はありません。",
        launch: "アプリを起動する",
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
