//! Git 备忘录：常用命令分组速查，支持搜索与一键复制。

use crate::plugins::Page;
use crate::plugins::dev::memo::{MemoEntry, MemoGroup, MemoPage, MemoSpec};

static INIT: [MemoEntry; 4] = [
    MemoEntry {
        title: "新建仓库",
        body: "git init",
        hint: "在当前目录创建 .git，之后即可提交。",
    },
    MemoEntry {
        title: "克隆仓库",
        body: "git clone https://example.com/owner/repo.git",
        hint: "把远端仓库连历史一起取到本地。",
    },
    MemoEntry {
        title: "关联远端",
        body: "git remote add origin https://example.com/owner/repo.git",
        hint: "origin 是约定俗成的远端名，可自行更换。",
    },
    MemoEntry {
        title: "设置提交身份",
        body: "git config user.name \"你的名字\"\ngit config user.email \"you@example.com\"",
        hint: "去掉 --global 只对当前仓库生效。",
    },
];

static COMMIT: [MemoEntry; 5] = [
    MemoEntry {
        title: "提交暂存内容",
        body: "git commit -m \"说明这次改了什么\"",
        hint: "只提交已暂存的文件。",
    },
    MemoEntry {
        title: "暂存并提交所有改动",
        body: "git commit -am \"说明\"",
        hint: "只对已跟踪文件生效，新文件仍需先 add。",
    },
    MemoEntry {
        title: "修改上一条提交",
        body: "git commit --amend",
        hint: "还没推送时用来补文件或改说明；已推送会改写历史。",
    },
    MemoEntry {
        title: "空提交",
        body: "git commit --allow-empty -m \"触发构建\"",
        hint: "常用于手动触发 CI。",
    },
    MemoEntry {
        title: "按指定作者提交",
        body: "git commit --author=\"名字 <you@example.com>\" -m \"说明\"",
        hint: "适合代提交别人的补丁。",
    },
];

static BRANCH: [MemoEntry; 5] = [
    MemoEntry {
        title: "新建并切换分支",
        body: "git switch -c feature/login",
        hint: "老版本 Git 用 git checkout -b。",
    },
    MemoEntry {
        title: "切换分支",
        body: "git switch main",
        hint: "工作区有未提交改动时可能被拒绝。",
    },
    MemoEntry {
        title: "列出分支",
        body: "git branch -vv",
        hint: "附带每个分支的上游与领先/落后提交数。",
    },
    MemoEntry {
        title: "删除分支",
        body: "git branch -d feature/login",
        hint: "未合并的分支要换成 -D 强制删除。",
    },
    MemoEntry {
        title: "合并分支",
        body: "git merge feature/login",
        hint: "想保留一条直线历史时改用 git rebase。",
    },
];

static UNDO: [MemoEntry; 5] = [
    MemoEntry {
        title: "撤销工作区改动",
        body: "git restore path/to/file",
        hint: "丢弃未暂存的修改，无法找回。",
    },
    MemoEntry {
        title: "取消暂存",
        body: "git restore --staged path/to/file",
        hint: "文件回到未暂存状态，改动仍在。",
    },
    MemoEntry {
        title: "回退到某次提交",
        body: "git reset --hard HEAD~1",
        hint: "会丢弃之后的提交与工作区改动，先确认再执行。",
    },
    MemoEntry {
        title: "生成反向提交",
        body: "git revert <commit>",
        hint: "已推送的历史用这种方式撤销更安全。",
    },
    MemoEntry {
        title: "临时收起改动",
        body: "git stash push -m \"临时保存\"",
        hint: "用 git stash pop 取回。",
    },
];

static REMOTE: [MemoEntry; 5] = [
    MemoEntry {
        title: "拉取并变基",
        body: "git pull --rebase",
        hint: "把本地提交接到远端最新提交之后，历史更干净。",
    },
    MemoEntry {
        title: "推送新分支",
        body: "git push -u origin feature/login",
        hint: "-u 记住上游，之后直接 git push 即可。",
    },
    MemoEntry {
        title: "查看远端",
        body: "git remote -v",
        hint: "确认 fetch 与 push 用的是哪个地址。",
    },
    MemoEntry {
        title: "清理已删除的远端分支引用",
        body: "git fetch --prune",
        hint: "远端分支被删后，本地列表不会自动更新。",
    },
    MemoEntry {
        title: "删除远端分支",
        body: "git push origin --delete feature/login",
        hint: "只删远端，本地分支仍在。",
    },
];

static LOG: [MemoEntry; 5] = [
    MemoEntry {
        title: "单行历史",
        body: "git log --oneline --graph --decorate",
        hint: "图形化显示分支与标签位置。",
    },
    MemoEntry {
        title: "某文件的改动历史",
        body: "git log -p -- path/to/file",
        hint: "附带每次提交的具体差异。",
    },
    MemoEntry {
        title: "按作者筛选",
        body: "git log --author=\"名字\" --since=\"2 weeks ago\"",
        hint: "时间支持 yesterday、2024-01-01 等写法。",
    },
    MemoEntry {
        title: "查看某次提交",
        body: "git show <commit>",
        hint: "提交哈希取前 7 位即可。",
    },
    MemoEntry {
        title: "谁改了某一行",
        body: "git blame -L 10,20 path/to/file",
        hint: "定位问题行的最后修改者与提交。",
    },
];

static STAGE: [MemoEntry; 5] = [
    MemoEntry {
        title: "查看状态",
        body: "git status -sb",
        hint: "短格式并显示分支与上游差距。",
    },
    MemoEntry {
        title: "暂存指定文件",
        body: "git add path/to/file",
        hint: "git add -A 会暂存全部新增、修改与删除。",
    },
    MemoEntry {
        title: "交互式挑选暂存",
        body: "git add -p",
        hint: "按代码块逐段确认，适合把一次改动拆成多条提交。",
    },
    MemoEntry {
        title: "查看未暂存的差异",
        body: "git diff",
        hint: "加 --staged 看已暂存的差异。",
    },
    MemoEntry {
        title: "查看谁改了哪些文件",
        body: "git diff --stat HEAD~3",
        hint: "只看改动规模，不输出具体内容。",
    },
];

static GROUPS: [MemoGroup; 7] = [
    MemoGroup {
        name: "初始化",
        entries: &INIT,
    },
    MemoGroup {
        name: "提交",
        entries: &COMMIT,
    },
    MemoGroup {
        name: "分支",
        entries: &BRANCH,
    },
    MemoGroup {
        name: "撤销",
        entries: &UNDO,
    },
    MemoGroup {
        name: "远程",
        entries: &REMOTE,
    },
    MemoGroup {
        name: "日志",
        entries: &LOG,
    },
    MemoGroup {
        name: "暂存",
        entries: &STAGE,
    },
];

static SPEC: MemoSpec = MemoSpec {
    groups: &GROUPS,
    search_hint: "搜索命令或说明，例如 rebase、撤销",
    note: "命令里的路径、分支名与提交哈希都是占位，复制后按实际情况替换。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(MemoPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::dev::memo::filter;

    #[test]
    fn groups_cover_every_section() {
        assert_eq!(GROUPS.len(), 7);
        assert_eq!(
            GROUPS.iter().map(|g| g.name).collect::<Vec<_>>(),
            vec!["初始化", "提交", "分支", "撤销", "远程", "日志", "暂存"]
        );
        assert!(GROUPS.iter().all(|g| !g.entries.is_empty()));
    }

    #[test]
    fn search_finds_commands_across_groups() {
        let hits = filter(&GROUPS, "pull --rebase");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0.name, "远程");
        assert!(hits[0].1[0].body.contains("--rebase"));

        // 关键词可能同时命中多个分组，返回的是分组列表而不是单条。
        let wide = filter(&GROUPS, "rebase");
        assert!(wide.len() >= 2, "rebase 应命中多个分组");
        assert!(wide.iter().any(|(group, _)| group.name == "远程"));
    }

    #[test]
    fn search_matches_chinese_hint_and_returns_nothing_for_unknown() {
        assert_eq!(filter(&GROUPS, "撤销").len(), 1);
        assert!(filter(&GROUPS, "完全不存在的东西").is_empty());
    }
}
