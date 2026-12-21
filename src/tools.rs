//! 内置工具数据与启动。

/// 一个内置工具：同时供主界面和悬浮条搜索使用。
pub struct Tool {
    pub id: &'static str,
    pub glyph: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub category: &'static str,
    pub keywords: &'static str,
    pub action: &'static str,
}

pub const TOOLS: [Tool; 25] = [
    Tool {
        id: "control-panel",
        glyph: "控",
        title: "控制面板",
        desc: "打开经典控制面板",
        category: "系统工具",
        keywords: "control panel kongzhimianban",
        action: "control.exe",
    },
    Tool {
        id: "settings",
        glyph: "设",
        title: "Windows 设置",
        desc: "打开 Windows 设置主页",
        category: "系统工具",
        keywords: "settings shezhi set",
        action: "ms-settings:",
    },
    Tool {
        id: "this-pc",
        glyph: "电",
        title: "此电脑",
        desc: "打开此电脑，浏览磁盘与设备",
        category: "系统工具",
        keywords: "this pc cidiannao explorer",
        action: "explorer.exe ::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
    },
    Tool {
        id: "explorer",
        glyph: "资",
        title: "文件资源管理器",
        desc: "打开文件资源管理器",
        category: "系统工具",
        keywords: "explorer files ziyuan guanliqi",
        action: "explorer.exe",
    },
    Tool {
        id: "task-manager",
        glyph: "任",
        title: "任务管理器",
        desc: "查看进程、性能与启动项",
        category: "系统工具",
        keywords: "task manager renwu guanliqi",
        action: "taskmgr.exe",
    },
    Tool {
        id: "device-manager",
        glyph: "备",
        title: "设备管理器",
        desc: "查看和管理硬件设备",
        category: "系统工具",
        keywords: "device manager shebei guanliqi",
        action: "devmgmt.msc",
    },
    Tool {
        id: "disk-management",
        glyph: "盘",
        title: "磁盘管理",
        desc: "管理磁盘分区与卷",
        category: "系统工具",
        keywords: "disk management cipan guanli",
        action: "diskmgmt.msc",
    },
    Tool {
        id: "services",
        glyph: "服",
        title: "服务",
        desc: "查看和启停 Windows 服务",
        category: "系统工具",
        keywords: "services fuwu",
        action: "services.msc",
    },
    Tool {
        id: "system-info",
        glyph: "信",
        title: "系统信息",
        desc: "查看系统摘要与硬件信息",
        category: "系统工具",
        keywords: "system information xitong xinxi msinfo",
        action: "msinfo32.exe",
    },
    Tool {
        id: "task-scheduler",
        glyph: "划",
        title: "任务计划程序",
        desc: "管理计划任务",
        category: "系统工具",
        keywords: "task scheduler renwu jihua",
        action: "taskschd.msc",
    },
    Tool {
        id: "event-viewer",
        glyph: "事",
        title: "事件查看器",
        desc: "查看系统与应用程序日志",
        category: "系统工具",
        keywords: "event viewer shijian chakanqi",
        action: "eventvwr.msc",
    },
    Tool {
        id: "system-configuration",
        glyph: "配",
        title: "系统配置",
        desc: "启动项与启动模式",
        category: "系统工具",
        keywords: "msconfig system configuration qidong",
        action: "msconfig.exe",
    },
    Tool {
        id: "resource-monitor",
        glyph: "源",
        title: "资源监视器",
        desc: "查看资源占用",
        category: "系统工具",
        keywords: "resource monitor ziyuan jianshiqi resmon",
        action: "resmon.exe",
    },
    Tool {
        id: "remote-desktop",
        glyph: "远",
        title: "远程桌面连接",
        desc: "连接到远程桌面",
        category: "系统工具",
        keywords: "remote desktop yuancheng mstsc",
        action: "mstsc.exe",
    },
    Tool {
        id: "environment-variables",
        glyph: "环",
        title: "环境变量",
        desc: "编辑用户与系统环境变量",
        category: "系统工具",
        keywords: "environment variables huanjing bianliang",
        action: "rundll32.exe sysdm.cpl,EditEnvironmentVariables",
    },
    Tool {
        id: "uninstall-programs",
        glyph: "卸",
        title: "卸载程序",
        desc: "打开已安装应用列表",
        category: "系统工具",
        keywords: "uninstall apps xiezai chengxu",
        action: "appwiz.cpl",
    },
    Tool {
        id: "power-options",
        glyph: "电",
        title: "电源选项",
        desc: "选择电源计划",
        category: "系统工具",
        keywords: "power options dianyuan xuanxiang",
        action: "powercfg.cpl",
    },
    Tool {
        id: "mouse-settings",
        glyph: "鼠",
        title: "鼠标设置",
        desc: "鼠标指针与灵敏度",
        category: "系统工具",
        keywords: "mouse shubiao main.cpl",
        action: "main.cpl",
    },
    Tool {
        id: "powershell",
        glyph: "P",
        title: "Windows PowerShell",
        desc: "打开 Windows PowerShell",
        category: "开发工具",
        keywords: "powershell shell",
        action: "powershell.exe",
    },
    Tool {
        id: "cmd",
        glyph: "命",
        title: "命令提示符",
        desc: "打开命令提示符",
        category: "开发工具",
        keywords: "cmd command prompt mingling tishifu",
        action: "cmd.exe",
    },
    Tool {
        id: "terminal",
        glyph: "终",
        title: "Windows 终端",
        desc: "优先打开 Windows 终端，未安装时回退 PowerShell",
        category: "开发工具",
        keywords: "terminal zhongduan wt",
        action: "wt.exe",
    },
    Tool {
        id: "regedit",
        glyph: "注",
        title: "注册表编辑器",
        desc: "打开注册表编辑器，Windows 可能请求提升权限",
        category: "开发工具",
        keywords: "regedit registry zhucebiao",
        action: "regedit.exe",
    },
    Tool {
        id: "notepad",
        glyph: "记",
        title: "记事本",
        desc: "打开记事本",
        category: "办公效率",
        keywords: "notepad jishiben",
        action: "notepad.exe",
    },
    Tool {
        id: "paint",
        glyph: "画",
        title: "画图",
        desc: "打开画图",
        category: "图像媒体",
        keywords: "paint huatu",
        action: "mspaint.exe",
    },
    Tool {
        id: "snipping-tool",
        glyph: "截",
        title: "截图工具",
        desc: "截图与录屏",
        category: "图像媒体",
        keywords: "snipping screenshot jietu",
        action: "snippingtool.exe",
    },
];

/// 用 `cmd /C start` 启动工具，返回是否成功拉起命令。
pub fn launch(tool: &Tool) -> bool {
    std::process::Command::new("cmd")
        .args(["/C", "start", "", tool.action])
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = TOOLS.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TOOLS.len());
    }

    #[test]
    fn category_counts_match_navigation() {
        let count = |c: &str| TOOLS.iter().filter(|t| t.category == c).count();
        assert_eq!(count("系统工具"), 18);
        assert_eq!(count("开发工具"), 4);
        assert_eq!(count("办公效率"), 1);
        assert_eq!(count("图像媒体"), 2);
        assert_eq!(
            count("系统工具") + count("开发工具") + count("办公效率") + count("图像媒体"),
            TOOLS.len()
        );
    }
}
