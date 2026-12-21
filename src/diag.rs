//! 命令行自检模式（--dump / --scan），供脚本与集成测试验证索引和检索链路。

use crate::platform;
use crate::search::launcher::Launcher;
use crate::search::{finder, launcher};
use crate::store::{self, Store};

/// --dump：把索引与几条查询的结果打到标准输出，便于脚本化自检。
pub fn dump_stats() -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::load();
    let mut launcher = Launcher::with_file_settings(store.file.clone());
    let cached_icons = launcher.apps.icon_count();
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(5) {
        launcher.poll();
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    println!("apps={}", launcher.apps.apps.len());
    println!(
        "icons={} (启动即缓存 {cached_icons}) checked={}",
        launcher.apps.icon_count(),
        launcher.apps.icon_checked_count()
    );
    println!("bookmarks={}", launcher.bookmarks.len());
    println!("settings={}", launcher.settings.len());
    println!("files={}", launcher.files.len());
    println!(
        "mem ws={:.1}MB private={:.1}MB",
        platform::working_set_mb(),
        platform::private_mb()
    );
    println!("file-index={}", launcher.files.status());
    if let Some(stats) = launcher.files.index_stats() {
        println!(
            "index-stats entries={} dirs={} names={} entry_size={}",
            stats.0, stats.1, stats.2, stats.3
        );
    }
    println!("clips={}", launcher.clips.entries().len());
    let now = store::now_secs();
    for query in [
        "calc",
        "显示",
        "github",
        "控制面板",
        "kzmb",
        "=12*30",
        "~报告",
        "~chrome",
    ] {
        let started = std::time::Instant::now();
        let hits = launcher.search(query, &store, now, launcher::SearchOptions::PALETTE);
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        println!("query {query:?} -> {} hits in {ms:.2} ms", hits.len());
        for hit in hits.iter().take(3) {
            println!(
                "   [{}:{}] {}{} / {}",
                hit.group.label(),
                hit.tag.as_deref().unwrap_or(""),
                if hit.icon.is_some() { "[图标] " } else { "" },
                hit.title,
                hit.subtitle
            );
        }
    }
    for (label, kind, sort) in [
        (
            "文档+大小",
            Some(finder::FileKind::Document),
            finder::FileSort::Size,
        ),
        (
            "图片+修改时间",
            Some(finder::FileKind::Image),
            finder::FileSort::Modified,
        ),
        ("相关度", None, finder::FileSort::Relevance),
    ] {
        let started = std::time::Instant::now();
        let hits = launcher.search(
            "~报告",
            &store,
            now,
            launcher::SearchOptions::PALETTE.with_files(kind, sort),
        );
        println!(
            "file-controls {label} -> {} hits in {:.2} ms",
            hits.len(),
            started.elapsed().as_secs_f32() * 1000.0
        );
        for hit in hits.iter().take(2) {
            println!(
                "   [{}] {} / {}",
                hit.tag.as_deref().unwrap_or(""),
                hit.title,
                hit.subtitle
            );
        }
    }
    let started = std::time::Instant::now();
    let recent = launcher.search("~", &store, now, launcher::SearchOptions::PALETTE);
    println!(
        "query \"~\" -> {} recent hits in {:.2} ms",
        recent.len(),
        started.elapsed().as_secs_f32() * 1000.0
    );
    for query in [
        "~*.pdf",
        "~报告 size:>20M",
        "~modified:today",
        "~in:下载",
        "~ysbg",
        "~size:>50M",
    ] {
        let started = std::time::Instant::now();
        let hits = launcher.search(query, &store, now, launcher::SearchOptions::PALETTE);
        println!(
            "syntax {query:?} -> {} hits in {:.2} ms",
            hits.len(),
            started.elapsed().as_secs_f32() * 1000.0
        );
        for hit in hits.iter().take(2) {
            println!(
                "   [{}] {} / {}",
                hit.tag.as_deref().unwrap_or(""),
                hit.title,
                hit.subtitle
            );
        }
    }
    Ok(())
}

/// --scan：等文件索引建完，打印条目数、耗时与几条文件查询的延迟。仅供脚本自检。
pub fn scan_stats() -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::load();
    let mut finder = finder::Finder::build_with(store.file.clone());
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(300) {
        finder.poll();
        if !finder.building() && finder.len() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let mut report = String::new();
    let line = format!(
        "files={} status={:?} elapsed={:.2}s",
        finder.len(),
        finder.status(),
        started.elapsed().as_secs_f32()
    );
    println!("{line}");
    report.push_str(&line);
    report.push('\n');
    for query in ["报告", "chrome", "setup", "项目"] {
        let t = std::time::Instant::now();
        let hits = finder.search(query, 12);
        let line = format!(
            "query {query:?} -> {} hits in {:.2} ms",
            hits.len(),
            t.elapsed().as_secs_f32() * 1000.0
        );
        println!("{line}");
        report.push_str(&line);
        report.push('\n');
        for (file, score) in hits.iter().take(3) {
            let line = format!("   {score}  {}", file.path.to_string_lossy());
            println!("{line}");
            report.push_str(&line);
            report.push('\n');
        }
        let t = std::time::Instant::now();
        let mut stat_count = 0usize;
        for (file, _) in hits.iter().take(12) {
            if finder::stat_file(&file.path).is_some() {
                stat_count += 1;
            }
        }
        let line = format!(
            "   metadata({stat_count}/12) in {:.2} ms",
            t.elapsed().as_secs_f32() * 1000.0
        );
        println!("{line}");
        report.push_str(&line);
        report.push('\n');
    }
    let _ = std::fs::write(std::env::temp_dir().join("rutools-scan.txt"), report);
    Ok(())
}
