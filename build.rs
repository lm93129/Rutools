//! 为 Windows MSVC 构建产物直接生成并嵌入应用图标资源（.res），
//! 无需依赖外部 rc.exe 或第三方构建依赖。

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// MOVEABLE (0x0010) | PURE (0x0020) | DISCARDABLE (0x1000)
const MEM_FLAGS: u16 = 0x1030;

fn main() {
    println!("cargo::rerun-if-changed=assets/rutools.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("缺少 CARGO_MANIFEST_DIR"));
    let ico_path = manifest_dir.join("assets").join("rutools.ico");
    let ico_bytes = fs::read(&ico_path)
        .unwrap_or_else(|e| panic!("读取图标文件 {} 失败: {e}", ico_path.display()));

    let res_bytes = ico_to_res(&ico_bytes);
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("缺少 OUT_DIR"));
    let res_path = out_dir.join("rutools.res");
    fs::write(&res_path, res_bytes)
        .unwrap_or_else(|e| panic!("写入资源文件 {} 失败: {e}", res_path.display()));

    // 仅链接到二进制目标（rutools.exe），不影响测试目标。
    println!("cargo::rustc-link-arg-bins={}", res_path.display());
}

fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("读取 u16 越界"))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("读取 u32 越界"))
}

fn push_resource_header(
    out: &mut Vec<u8>,
    data_size: u32,
    res_type: u16,
    res_name: u16,
    flags: u16,
) {
    // 32 字节标准 RESOURCEHEADER（序号形式 TYPE/NAME）
    out.extend_from_slice(&data_size.to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // TYPE ordinal marker
    out.extend_from_slice(&res_type.to_le_bytes()); // TYPE id
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // NAME ordinal marker
    out.extend_from_slice(&res_name.to_le_bytes()); // NAME id
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&flags.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&0u16.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
}

fn push_resource(out: &mut Vec<u8>, res_type: u16, res_name: u16, flags: u16, data: &[u8]) {
    let data_size = u32::try_from(data.len()).expect("资源数据超过 4GB");
    push_resource_header(out, data_size, res_type, res_name, flags);
    out.extend_from_slice(data);
    let pad = (4 - (data.len() % 4)) % 4;
    out.resize(out.len() + pad, 0);
}

fn ico_to_res(ico: &[u8]) -> Vec<u8> {
    assert!(ico.len() >= 6, "rutools.ico 过短，缺少 ICONDIR 头");
    let reserved = read_u16_le(ico, 0);
    let image_type = read_u16_le(ico, 2);
    let count = usize::from(read_u16_le(ico, 4));
    assert!(
        reserved == 0 && image_type == 1 && count >= 1,
        "rutools.ico 头非法：reserved={reserved} type={image_type} count={count}"
    );

    let dir_end = 6 + count * 16;
    assert!(
        ico.len() >= dir_end,
        "rutools.ico 过短，目录区不完整（len={}, need={dir_end}）",
        ico.len()
    );

    let mut out = Vec::with_capacity(ico.len() + 256);
    // Win32 .res 规范要求的 32 字节空资源头
    push_resource_header(&mut out, 0, 0, 0, 0);

    // GRPICONDIR 头（6 字节）+ count 个 14 字节条目
    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    group.extend_from_slice(&1u16.to_le_bytes()); // idType = 1 (icon)
    group.extend_from_slice(
        &u16::try_from(count)
            .expect("图标数量超出 u16")
            .to_le_bytes(),
    );

    for idx in 0..count {
        let entry_off = 6 + idx * 16;
        let entry = &ico[entry_off..entry_off + 16];
        let img_size = usize::try_from(read_u32_le(entry, 8)).expect("图标尺寸超出 usize");
        let img_offset = usize::try_from(read_u32_le(entry, 12)).expect("图标偏移超出 usize");
        let img_end = img_offset
            .checked_add(img_size)
            .expect("图标偏移 + 大小溢出");
        assert!(
            img_size > 0 && img_end <= ico.len(),
            "rutools.ico 第 {} 项越界：offset={img_offset} size={img_size} total={}",
            idx + 1,
            ico.len()
        );

        let icon_id = u16::try_from(idx + 1).expect("图标资源 ID 超出 u16");
        push_resource(
            &mut out,
            RT_ICON,
            icon_id,
            MEM_FLAGS,
            &ico[img_offset..img_end],
        );

        // 复制 ICONDIRENTRY 前 12 字节，末尾追加 2 字节 nID
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&icon_id.to_le_bytes());
    }

    push_resource(&mut out, RT_GROUP_ICON, 1, MEM_FLAGS, &group);
    out
}
