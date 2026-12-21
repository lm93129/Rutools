//! Windows 设置页目录：把常用的 `ms-settings:` 页面做成可搜索条目。
//!
//! 设置页没有统一的本地索引可读，这里维护一份人工整理的目录；URI 均在本机 Windows 11 上逐个实测，
//! 打不开时由 ShellExecute 自己报错，不影响其它结果。

use crate::search::{self, Pinyin};

/// 一个设置页。
pub struct SettingItem {
    pub title: &'static str,
    title_lower: String,
    english_lower: String,
    pub uri: &'static str,
    uri_lower: String,
    pub category: &'static str,
    keywords_lower: String,
    pinyin: Option<Pinyin>,
}

/// 设置页索引。
pub struct SettingsIndex {
    items: Vec<SettingItem>,
}

impl SettingsIndex {
    pub fn new() -> Self {
        let items = PAGES
            .iter()
            .map(|(title, english, uri, category, keywords)| SettingItem {
                title,
                title_lower: title.to_lowercase(),
                english_lower: english.to_lowercase(),
                uri,
                uri_lower: uri.to_lowercase(),
                category,
                keywords_lower: keywords.to_lowercase(),
                pinyin: search::pinyin_of(title),
            })
            .collect();
        Self { items }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<(usize, i32)> {
        let mut out = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            let fields = [
                (item.title_lower.as_str(), item.pinyin.as_ref(), 100),
                (item.english_lower.as_str(), None, 80),
                (item.keywords_lower.as_str(), None, 75),
                (item.uri_lower.as_str(), None, 30),
            ];
            if let Some(score) = search::best_score_lower(query, &fields) {
                out.push((index, score));
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.1));
        out.truncate(limit);
        out
    }

    pub fn item(&self, index: usize) -> Option<&SettingItem> {
        self.items.get(index)
    }
}

// 注：Windows 安全中心使用独立协议 `windowsdefender://`（不在 `ms-settings:` 命名空间内），
// 故不混入本表；`ms-settings:display-advanced` 曾被记录与 `display` 同页，待目标 Win11 版本复核。
const PAGES: &[(&str, &str, &str, &str, &str)] = &[
    (
        "显示设置",
        "Display",
        "ms-settings:display",
        "系统",
        "显示 屏幕 分辨率 display screen",
    ),
    (
        "高级显示/刷新率",
        "Advanced display",
        "ms-settings:display-advanced",
        "系统",
        "刷新率 刷新 高级显示 refresh rate",
    ),
    (
        "显卡/高级图形",
        "Advanced graphics / GPU",
        "ms-settings:display-advancedgraphics",
        "系统",
        "显卡 GPU 图形性能 graphics gpu",
    ),
    (
        "夜间模式",
        "Night light",
        "ms-settings:nightlight",
        "系统",
        "护眼 蓝光 色温 night light",
    ),
    (
        "投影到此电脑",
        "Project to this PC",
        "ms-settings:project",
        "系统",
        "投屏 投影 无线显示 miracast project",
    ),
    (
        "多任务处理",
        "Multitasking",
        "ms-settings:multitasking",
        "系统",
        "分屏 贴靠 虚拟桌面 snap multitask",
    ),
    (
        "剪贴板",
        "Clipboard",
        "ms-settings:clipboard",
        "系统",
        "剪贴板 历史 win+v clipboard",
    ),
    (
        "远程桌面",
        "Remote Desktop",
        "ms-settings:remotedesktop",
        "系统",
        "远程桌面 rdp 远程连接 remote",
    ),
    (
        "就近共享",
        "Nearby sharing",
        "ms-settings:crossdevice",
        "系统",
        "附近共享 跨设备 共享 share nearby",
    ),
    (
        "存储设置",
        "Storage",
        "ms-settings:storagesense",
        "系统",
        "存储 磁盘 C盘 storage disk",
    ),
    (
        "存储感知",
        "Storage Sense",
        "ms-settings:storagepolicies",
        "系统",
        "存储感知 清理 临时文件 storage sense",
    ),
    (
        "磁盘和卷",
        "Disks and volumes",
        "ms-settings:disksandvolumes",
        "系统",
        "磁盘 分区 卷 disk volume",
    ),
    (
        "保存新内容位置",
        "Save locations",
        "ms-settings:savelocations",
        "系统",
        "保存位置 默认路径 下载目录 save location",
    ),
    (
        "电源和电池",
        "Power and battery",
        "ms-settings:powersleep",
        "系统",
        "电源 电池 睡眠 power battery",
    ),
    (
        "节电模式",
        "Battery saver",
        "ms-settings:batterysaver",
        "系统",
        "省电 节电 低电量 battery saver",
    ),
    (
        "电源模式/节能建议",
        "Power mode",
        "ms-settings:energyrecommendations",
        "系统",
        "电源模式 节能 平衡 power mode",
    ),
    (
        "所有声音设备",
        "All sound devices",
        "ms-settings:sound-devices",
        "系统",
        "音频设备 输入 输出 audio device",
    ),
    (
        "音量混合器",
        "Volume mixer",
        "ms-settings:apps-volume",
        "系统",
        "音量 应用音量 mixer volume per-app",
    ),
    (
        "通知",
        "Notifications",
        "ms-settings:notifications",
        "系统",
        "通知 横幅 提示 notification banner",
    ),
    (
        "专注/勿扰",
        "Focus (Do not disturb)",
        "ms-settings:quiethours",
        "系统",
        "专注 勿扰 免打扰 focus do",
    ),
    (
        "游戏模式",
        "Game Mode",
        "ms-settings:gaming-gamemode",
        "系统",
        "游戏模式 性能 game mode",
    ),
    (
        "游戏录制/摄像",
        "Captures",
        "ms-settings:gaming-gamedvr",
        "系统",
        "录屏 游戏录制 截图 captures game",
    ),
    (
        "Game Bar",
        "Game Bar",
        "ms-settings:gaming-gamebar",
        "系统",
        "游戏栏 覆盖层 xbox game",
    ),
    (
        "发展人员选项/开发者",
        "For developers",
        "ms-settings:developers",
        "系统",
        "开发者 旁加载 终端 developer sideload",
    ),
    (
        "疑难解答",
        "Troubleshoot",
        "ms-settings:troubleshoot",
        "系统",
        "疑难解答 修复 问题 fix troubleshoot",
    ),
    (
        "恢复",
        "Recovery",
        "ms-settings:recovery",
        "系统",
        "恢复 重置 还原 recovery reset",
    ),
    (
        "激活",
        "Activation",
        "ms-settings:activation",
        "系统",
        "激活 产品密钥 许可证 activation license",
    ),
    (
        "系统信息/关于",
        "About / System info",
        "ms-settings:about",
        "系统",
        "关于 系统信息 版本 about system",
    ),
    (
        "背景",
        "Background",
        "ms-settings:personalization-background",
        "显示与个性化",
        "背景 壁纸 幻灯片 background wallpaper",
    ),
    (
        "颜色",
        "Colors",
        "ms-settings:colors",
        "显示与个性化",
        "颜色 深色模式 强调色 colors dark",
    ),
    (
        "主题",
        "Themes",
        "ms-settings:themes",
        "显示与个性化",
        "主题 桌面主题 themes zhuti",
    ),
    (
        "锁屏界面",
        "Lock screen",
        "ms-settings:lockscreen",
        "显示与个性化",
        "锁屏 屏幕保护 lock screen",
    ),
    (
        "任务栏",
        "Taskbar",
        "ms-settings:taskbar",
        "显示与个性化",
        "任务栏 托盘 图标 taskbar tray",
    ),
    (
        "开始菜单",
        "Start menu",
        "ms-settings:personalization-start",
        "显示与个性化",
        "开始菜单 推荐 磁贴 start menu",
    ),
    (
        "字体",
        "Fonts",
        "ms-settings:fonts",
        "显示与个性化",
        "字体 安装字体 font ziti",
    ),
    (
        "动态光效",
        "Dynamic lighting",
        "ms-settings:personalization-lighting",
        "显示与个性化",
        "灯效 RGB 动态光效 lighting dongtailiangguang",
    ),
    (
        "安装的应用",
        "Installed apps",
        "ms-settings:appsfeatures",
        "应用",
        "卸载 应用 程序 uninstall installed",
    ),
    (
        "默认应用",
        "Default apps",
        "ms-settings:defaultapps",
        "应用",
        "默认 打开方式 关联 default apps",
    ),
    (
        "启动应用",
        "Startup apps",
        "ms-settings:startupapps",
        "应用",
        "开机启动 自启 startup boot",
    ),
    (
        "可选功能",
        "Optional features",
        "ms-settings:optionalfeatures",
        "应用",
        "可选功能 添加功能 optional features",
    ),
    (
        "账户信息",
        "Your info",
        "ms-settings:yourinfo",
        "账户",
        "账户 头像 账户信息 account profile",
    ),
    (
        "电子邮件和账户",
        "Email & accounts",
        "ms-settings:emailandaccounts",
        "账户",
        "邮件 账户 工作 email accounts",
    ),
    (
        "登录选项",
        "Sign-in options",
        "ms-settings:signinoptions",
        "账户",
        "登录 密码 PIN pin hello",
    ),
    (
        "其他用户",
        "Other users",
        "ms-settings:otherusers",
        "账户",
        "其他用户 家庭成员 添加用户 other users",
    ),
    (
        "日期和时间",
        "Date & time",
        "ms-settings:dateandtime",
        "时间和语言",
        "日期 时间 时区 date time",
    ),
    (
        "语言和区域",
        "Language & region",
        "ms-settings:regionlanguage",
        "时间和语言",
        "语言 区域 输入法 language region",
    ),
    (
        "输入/触摸键盘",
        "Typing",
        "ms-settings:typing",
        "时间和语言",
        "输入 文本建议 触摸键盘 typing keyboard",
    ),
    (
        "辅助功能",
        "Accessibility",
        "ms-settings:easeofaccess",
        "辅助功能",
        "辅助功能 无障碍 文本大小 accessibility fuzhu",
    ),
    (
        "文本大小",
        "Text size",
        "ms-settings:easeofaccess-display",
        "辅助功能",
        "文字大小 文本大小 text size",
    ),
    (
        "鼠标指针和触控",
        "Mouse pointer & touch",
        "ms-settings:easeofaccess-mousepointer",
        "辅助功能",
        "鼠标指针 指针大小 触控 pointer mouse",
    ),
    (
        "颜色滤镜",
        "Color filters",
        "ms-settings:easeofaccess-colorfilter",
        "辅助功能",
        "颜色滤镜 色盲 对比度 color filter",
    ),
    (
        "讲述人",
        "Narrator",
        "ms-settings:easeofaccess-narrator",
        "辅助功能",
        "讲述人 屏幕阅读器 narrator reading",
    ),
    (
        "放大镜",
        "Magnifier",
        "ms-settings:easeofaccess-magnifier",
        "辅助功能",
        "放大镜 缩放 magnifier fangdajing",
    ),
    (
        "键盘（粘滞键）",
        "Keyboard",
        "ms-settings:easeofaccess-keyboard",
        "辅助功能",
        "粘滞键 筛选键 键盘 accessibility sticky",
    ),
    (
        "位置",
        "Location",
        "ms-settings:privacy-location",
        "隐私",
        "定位 位置 location weizhi",
    ),
    (
        "摄像头",
        "Camera",
        "ms-settings:privacy-webcam",
        "隐私",
        "相机 摄像头 权限 camera webcam",
    ),
    (
        "麦克风",
        "Microphone",
        "ms-settings:privacy-microphone",
        "隐私",
        "麦克风 权限 microphone maikefeng",
    ),
    (
        "通知",
        "Notifications",
        "ms-settings:privacy-notifications",
        "隐私",
        "通知访问权限 通知 notification tongzhi",
    ),
    (
        "搜索",
        "Search",
        "ms-settings:search",
        "隐私",
        "搜索 索引 搜索历史 search index",
    ),
    (
        "Windows 更新",
        "Windows Update",
        "ms-settings:windowsupdate",
        "更新",
        "更新 检查更新 补丁 update windows",
    ),
    (
        "更新历史记录",
        "Update history",
        "ms-settings:windowsupdate-history",
        "更新",
        "更新历史 补丁 KB history gengxin",
    ),
    (
        "高级选项",
        "Advanced options",
        "ms-settings:windowsupdate-options",
        "更新",
        "高级选项 其他产品更新 advanced options",
    ),
    (
        "可选更新",
        "Optional updates",
        "ms-settings:windowsupdate-optionalupdates",
        "更新",
        "可选更新 驱动 optional updates",
    ),
    (
        "重启选项",
        "Restart options",
        "ms-settings:windowsupdate-restartoptions",
        "更新",
        "重启 计划重启 restart chongqi",
    ),
    (
        "传递优化",
        "Delivery Optimization",
        "ms-settings:delivery-optimization",
        "更新",
        "传递优化 下载加速 delivery optimization",
    ),
    (
        "预览体验计划",
        "Windows Insider",
        "ms-settings:windowsinsider",
        "更新",
        "预览体验 Insider 测试版 insider preview",
    ),
    (
        "网络和 Internet",
        "Network & internet",
        "ms-settings:network",
        "网络",
        "网络 互联网 wifi network",
    ),
    (
        "WLAN",
        "Wi-Fi",
        "ms-settings:network-wifi",
        "网络",
        "wifi 无线 无线网络 wireless",
    ),
    (
        "以太网",
        "Ethernet",
        "ms-settings:network-ethernet",
        "网络",
        "有线 以太网 ethernet youxian",
    ),
    (
        "VPN",
        "VPN",
        "ms-settings:network-vpn",
        "网络",
        "vpn 虚拟专网 远程接入 vpn",
    ),
    (
        "代理",
        "Proxy",
        "ms-settings:network-proxy",
        "网络",
        "代理 代理服务器 proxy 代理设置 daili",
    ),
    (
        "飞行模式",
        "Airplane mode",
        "ms-settings:network-airplanemode",
        "网络",
        "飞行模式 飞机 airplane mode",
    ),
    (
        "移动热点",
        "Mobile hotspot",
        "ms-settings:network-mobilehotspot",
        "网络",
        "热点 共享网络 hotspot redian",
    ),
    (
        "高级网络设置",
        "Advanced network settings",
        "ms-settings:network-advancedsettings",
        "网络",
        "网络适配器 网卡 共享设置 adapter wangka",
    ),
    (
        "蓝牙和其他设备",
        "Bluetooth & devices",
        "ms-settings:bluetooth",
        "设备",
        "蓝牙 配对 设备 bluetooth pair",
    ),
    (
        "鼠标",
        "Mouse",
        "ms-settings:mousetouchpad",
        "设备",
        "鼠标 指针速度 滚轮 mouse pointer",
    ),
    (
        "USB",
        "USB",
        "ms-settings:usb",
        "设备",
        "usb 连接通知 设备 usb",
    ),
    (
        "笔和 Windows Ink",
        "Pen & Windows Ink",
        "ms-settings:pen",
        "设备",
        "手写 笔 手写笔 pen ink",
    ),
    (
        "打印机和扫描仪",
        "Printers & scanners",
        "ms-settings:printers",
        "设备",
        "打印机 扫描仪 添加打印机 printer scanner",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_display_and_update() {
        let index = SettingsIndex::new();
        let hits = index.search("显示", 5);
        assert!(
            hits.iter()
                .any(|(i, _)| index.item(*i).unwrap().uri == "ms-settings:display")
        );
        let hits = index.search("update", 5);
        assert!(
            hits.iter()
                .any(|(i, _)| index.item(*i).unwrap().uri == "ms-settings:windowsupdate")
        );
    }

    #[test]
    fn finds_pinyin_initials() {
        let index = SettingsIndex::new();
        let hits = index.search("xs", 20);
        assert!(
            hits.iter()
                .any(|(i, _)| index.item(*i).unwrap().title == "显示设置")
        );
    }

    #[test]
    fn pages_uris_are_valid_unique_and_not_known_bad() {
        const KNOWN_BAD: &[&str] = &[
            "ms-settings:quietmomentshome",
            "ms-settings:savedgames",
            "ms-settings:mouse",
            "ms-settings:keyboard",
            "ms-settings:privacy-camera",
            "ms-settings:privacy-activityhistory",
            "ms-settings:windowsdefender",
            "ms-settings:installedapps",
            "ms-settings:energysaver",
        ];
        let mut seen = std::collections::HashSet::new();
        for (title, english, uri, category, keywords) in PAGES {
            assert!(!title.trim().is_empty(), "空中文标题: {uri}");
            assert!(!english.trim().is_empty(), "空英文标题: {uri}");
            assert!(!category.trim().is_empty(), "空分类: {uri}");
            assert!(!keywords.trim().is_empty(), "空关键词: {uri}");
            assert!(uri.starts_with("ms-settings:"), "非法 URI 前缀: {uri}");
            assert!(!KNOWN_BAD.contains(uri), "命中已知失效 URI: {uri}");
            assert!(seen.insert(*uri), "存在重复 URI: {uri}");
        }
    }
}
