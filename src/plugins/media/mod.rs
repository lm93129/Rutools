//! 图像媒体类工具。

pub mod camera;
pub mod color;
pub mod qr;
pub mod qr_canvas;
pub mod svg_placeholder;
pub mod wifi_qr;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "qrcode",
            "码",
            "二维码生成",
            "输入网址或文本实时生成高清二维码。",
            category::MEDIA,
            "qr qrcode qr-code-generator 二维码 扫码 链接 url 生成",
            PluginKind::QrCode,
        ),
        plugin(
            "color-picker",
            "色",
            "屏幕取色与配色",
            "像素级放大镜屏幕取色，自动生成 HEX / RGB / HSL。",
            category::MEDIA,
            "color picker 取色 颜色 屏幕 配色 hex rgb hsl hsv cmyk css 色值 转换 color converter",
            PluginKind::ColorPicker,
        ),
        plugin(
            "wifi-qr-code-generator",
            "网",
            "WiFi 二维码",
            "把 SSID 与密码编码成扫码即连的 WiFi 二维码。",
            category::MEDIA,
            "wifi qr 二维码 无线 网络 ssid 密码 扫码",
            PluginKind::Custom(wifi_qr::page),
        ),
        plugin(
            "camera-recorder",
            "摄",
            "摄像头拍照与录制",
            "原生采集摄像头画面，拍照存 PNG，录制存无声 GIF。",
            category::MEDIA,
            "camera 摄像头 拍照 录制 视频 相机 webcam",
            PluginKind::Custom(camera::page),
        ),
        plugin(
            "svg-placeholder-generator",
            "框",
            "SVG 占位图",
            "按尺寸与配色生成可直接内嵌的 SVG 占位图源码。",
            category::MEDIA,
            "svg placeholder 占位图 图片 尺寸 生成",
            PluginKind::Custom(svg_placeholder::page),
        ),
    ]
}
