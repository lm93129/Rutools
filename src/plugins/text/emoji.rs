//! Emoji 选择器：内置 380 多个常用 emoji，分组浏览、关键词搜索、一键复制。
//!
//! 每个条目记录字符本身、中文名称与搜索关键词；码点与 UTF-16 代理对在运行时推导。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{chip, note, stat};
use crate::theme::{Tokens, font_px};

/// Emoji 分组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Common,
    Face,
    Hand,
    Animal,
    Food,
    Travel,
    Object,
    Symbol,
}

impl Group {
    /// 全部八个分组，按界面上的展示顺序。
    pub const ALL: [Group; 8] = [
        Group::Common,
        Group::Face,
        Group::Hand,
        Group::Animal,
        Group::Food,
        Group::Travel,
        Group::Object,
        Group::Symbol,
    ];

    /// 分组的显示名。
    pub fn label(self) -> &'static str {
        match self {
            Group::Common => "常用",
            Group::Face => "表情",
            Group::Hand => "手势",
            Group::Animal => "动物",
            Group::Food => "食物",
            Group::Travel => "交通",
            Group::Object => "物体",
            Group::Symbol => "符号",
        }
    }
}

/// 一个 emoji 条目。
#[derive(Clone, Copy, Debug)]
pub struct Emoji {
    /// 字符本身（可能带变体选择符）。
    pub ch: &'static str,
    /// 中文名称。
    pub name: &'static str,
    /// 搜索关键词，空格分隔。
    pub keywords: &'static str,
    /// 所属分组。
    pub group: Group,
}

/// 内置的全部 emoji。
pub static EMOJIS: &[Emoji] = &[
    Emoji {
        ch: "😀",
        name: "咧嘴笑脸",
        keywords: "smile grin happy 开心 笑 脸",
        group: Group::Common,
    },
    Emoji {
        ch: "😂",
        name: "笑哭",
        keywords: "joy laugh tears 大笑",
        group: Group::Common,
    },
    Emoji {
        ch: "🥰",
        name: "爱心笑脸",
        keywords: "love 爱 喜欢 heart",
        group: Group::Common,
    },
    Emoji {
        ch: "😍",
        name: "花痴笑脸",
        keywords: "heart eyes 喜欢 色",
        group: Group::Common,
    },
    Emoji {
        ch: "🤔",
        name: "思考",
        keywords: "thinking hmm 想 疑问",
        group: Group::Common,
    },
    Emoji {
        ch: "😅",
        name: "苦笑冷汗",
        keywords: "sweat 尴尬 汗",
        group: Group::Common,
    },
    Emoji {
        ch: "😭",
        name: "放声大哭",
        keywords: "cry 哭 泪",
        group: Group::Common,
    },
    Emoji {
        ch: "😊",
        name: "害羞微笑",
        keywords: "blush 微笑 害羞",
        group: Group::Common,
    },
    Emoji {
        ch: "👍",
        name: "点赞",
        keywords: "thumbs up 赞 好",
        group: Group::Common,
    },
    Emoji {
        ch: "👎",
        name: "点踩",
        keywords: "thumbs down 踩 差评",
        group: Group::Common,
    },
    Emoji {
        ch: "👏",
        name: "鼓掌",
        keywords: "clap 拍手",
        group: Group::Common,
    },
    Emoji {
        ch: "🙏",
        name: "双手合十",
        keywords: "pray thanks 感谢 祈祷",
        group: Group::Common,
    },
    Emoji {
        ch: "💪",
        name: "加油",
        keywords: "muscle 肌肉 强壮",
        group: Group::Common,
    },
    Emoji {
        ch: "❤️",
        name: "红心",
        keywords: "heart 爱 心",
        group: Group::Common,
    },
    Emoji {
        ch: "🔥",
        name: "火焰",
        keywords: "fire hot 火 热门",
        group: Group::Common,
    },
    Emoji {
        ch: "✨",
        name: "闪亮",
        keywords: "sparkles 星星 闪光",
        group: Group::Common,
    },
    Emoji {
        ch: "🎉",
        name: "庆祝",
        keywords: "tada party 派对 礼花",
        group: Group::Common,
    },
    Emoji {
        ch: "✅",
        name: "对勾",
        keywords: "check 完成 正确",
        group: Group::Common,
    },
    Emoji {
        ch: "❌",
        name: "叉号",
        keywords: "cross 错误 错",
        group: Group::Common,
    },
    Emoji {
        ch: "⭐",
        name: "星星",
        keywords: "star 收藏 星",
        group: Group::Common,
    },
    Emoji {
        ch: "💯",
        name: "一百分",
        keywords: "hundred 满分",
        group: Group::Common,
    },
    Emoji {
        ch: "👌",
        name: "OK 手势",
        keywords: "ok 没问题 好",
        group: Group::Common,
    },
    Emoji {
        ch: "🥳",
        name: "派对脸",
        keywords: "party 庆祝",
        group: Group::Common,
    },
    Emoji {
        ch: "😎",
        name: "墨镜笑脸",
        keywords: "cool 酷 墨镜",
        group: Group::Common,
    },
    Emoji {
        ch: "🤝",
        name: "握手",
        keywords: "handshake 合作",
        group: Group::Common,
    },
    Emoji {
        ch: "💡",
        name: "灯泡",
        keywords: "idea 想法 点子",
        group: Group::Common,
    },
    Emoji {
        ch: "🚀",
        name: "火箭",
        keywords: "rocket 上线 发布",
        group: Group::Common,
    },
    Emoji {
        ch: "📌",
        name: "图钉",
        keywords: "pin 标记 固定",
        group: Group::Common,
    },
    Emoji {
        ch: "👀",
        name: "眼睛",
        keywords: "eyes 看 关注",
        group: Group::Common,
    },
    Emoji {
        ch: "🎯",
        name: "靶心",
        keywords: "target 目标 命中",
        group: Group::Common,
    },
    Emoji {
        ch: "😁",
        name: "露齿笑",
        keywords: "grin 笑",
        group: Group::Face,
    },
    Emoji {
        ch: "😄",
        name: "开心笑",
        keywords: "smile 笑",
        group: Group::Face,
    },
    Emoji {
        ch: "😃",
        name: "张嘴笑",
        keywords: "smile 笑",
        group: Group::Face,
    },
    Emoji {
        ch: "😆",
        name: "眯眼大笑",
        keywords: "laughing 笑",
        group: Group::Face,
    },
    Emoji {
        ch: "😉",
        name: "眨眼",
        keywords: "wink 眨",
        group: Group::Face,
    },
    Emoji {
        ch: "😋",
        name: "好吃",
        keywords: "yum 馋 美味",
        group: Group::Face,
    },
    Emoji {
        ch: "😛",
        name: "吐舌",
        keywords: "tongue 舌头",
        group: Group::Face,
    },
    Emoji {
        ch: "😜",
        name: "眨眼吐舌",
        keywords: "wink tongue",
        group: Group::Face,
    },
    Emoji {
        ch: "🤪",
        name: "滑稽",
        keywords: "crazy 疯狂 搞笑",
        group: Group::Face,
    },
    Emoji {
        ch: "🤩",
        name: "星星眼",
        keywords: "star struck 喜欢",
        group: Group::Face,
    },
    Emoji {
        ch: "🥸",
        name: "伪装",
        keywords: "disguise 假扮",
        group: Group::Face,
    },
    Emoji {
        ch: "🤗",
        name: "拥抱",
        keywords: "hug 抱",
        group: Group::Face,
    },
    Emoji {
        ch: "🤭",
        name: "偷笑",
        keywords: "偷笑 捂嘴",
        group: Group::Face,
    },
    Emoji {
        ch: "🤫",
        name: "嘘",
        keywords: "shush 安静",
        group: Group::Face,
    },
    Emoji {
        ch: "🫢",
        name: "捂嘴惊讶",
        keywords: "惊讶 捂嘴",
        group: Group::Face,
    },
    Emoji {
        ch: "😶",
        name: "无言",
        keywords: "沉默 无表情",
        group: Group::Face,
    },
    Emoji {
        ch: "😐",
        name: "平静脸",
        keywords: "neutral 平淡",
        group: Group::Face,
    },
    Emoji {
        ch: "😑",
        name: "面无表情",
        keywords: "expressionless 无语",
        group: Group::Face,
    },
    Emoji {
        ch: "😬",
        name: "龇牙",
        keywords: "grimace 尴尬",
        group: Group::Face,
    },
    Emoji {
        ch: "🙄",
        name: "翻白眼",
        keywords: "roll eyes",
        group: Group::Face,
    },
    Emoji {
        ch: "😏",
        name: "得意",
        keywords: "smirk 坏笑",
        group: Group::Face,
    },
    Emoji {
        ch: "😒",
        name: "不高兴",
        keywords: "unamused 不悦",
        group: Group::Face,
    },
    Emoji {
        ch: "😞",
        name: "失望",
        keywords: "disappointed",
        group: Group::Face,
    },
    Emoji {
        ch: "😔",
        name: "沮丧",
        keywords: "sad 难过",
        group: Group::Face,
    },
    Emoji {
        ch: "😟",
        name: "担心",
        keywords: "worried",
        group: Group::Face,
    },
    Emoji {
        ch: "😕",
        name: "困惑",
        keywords: "confused 疑惑",
        group: Group::Face,
    },
    Emoji {
        ch: "🙁",
        name: "有点难过",
        keywords: "slightly sad",
        group: Group::Face,
    },
    Emoji {
        ch: "😣",
        name: "痛苦",
        keywords: "persevere",
        group: Group::Face,
    },
    Emoji {
        ch: "😖",
        name: "难受",
        keywords: "confounded",
        group: Group::Face,
    },
    Emoji {
        ch: "😫",
        name: "疲惫",
        keywords: "tired 累",
        group: Group::Face,
    },
    Emoji {
        ch: "😩",
        name: "累坏了",
        keywords: "weary",
        group: Group::Face,
    },
    Emoji {
        ch: "🥺",
        name: "恳求",
        keywords: "pleading 可怜",
        group: Group::Face,
    },
    Emoji {
        ch: "😢",
        name: "流泪",
        keywords: "cry 哭",
        group: Group::Face,
    },
    Emoji {
        ch: "😤",
        name: "不服",
        keywords: "triumph 生气",
        group: Group::Face,
    },
    Emoji {
        ch: "😠",
        name: "生气",
        keywords: "angry",
        group: Group::Face,
    },
    Emoji {
        ch: "😈",
        name: "恶魔笑脸",
        keywords: "devil 坏",
        group: Group::Face,
    },
    Emoji {
        ch: "👻",
        name: "幽灵",
        keywords: "ghost 鬼",
        group: Group::Face,
    },
    Emoji {
        ch: "💩",
        name: "便便",
        keywords: "poop 屎",
        group: Group::Face,
    },
    Emoji {
        ch: "🤡",
        name: "小丑",
        keywords: "clown",
        group: Group::Face,
    },
    Emoji {
        ch: "👹",
        name: "怪物",
        keywords: "ogre 赤鬼",
        group: Group::Face,
    },
    Emoji {
        ch: "👺",
        name: "天狗",
        keywords: "goblin 妖怪",
        group: Group::Face,
    },
    Emoji {
        ch: "👽",
        name: "外星人",
        keywords: "alien",
        group: Group::Face,
    },
    Emoji {
        ch: "🤖",
        name: "机器人",
        keywords: "robot",
        group: Group::Face,
    },
    Emoji {
        ch: "😺",
        name: "猫笑脸",
        keywords: "cat 猫",
        group: Group::Face,
    },
    Emoji {
        ch: "😻",
        name: "爱心猫",
        keywords: "cat love 猫",
        group: Group::Face,
    },
    Emoji {
        ch: "🙈",
        name: "不看",
        keywords: "see no evil 猴子",
        group: Group::Face,
    },
    Emoji {
        ch: "🙉",
        name: "不听",
        keywords: "hear no evil 猴子",
        group: Group::Face,
    },
    Emoji {
        ch: "🙊",
        name: "不说",
        keywords: "speak no evil 猴子",
        group: Group::Face,
    },
    Emoji {
        ch: "😴",
        name: "睡觉",
        keywords: "sleep 睡",
        group: Group::Face,
    },
    Emoji {
        ch: "🤤",
        name: "流口水",
        keywords: "drool 馋",
        group: Group::Face,
    },
    Emoji {
        ch: "😪",
        name: "困",
        keywords: "sleepy 睡意",
        group: Group::Face,
    },
    Emoji {
        ch: "😷",
        name: "口罩",
        keywords: "mask 生病",
        group: Group::Face,
    },
    Emoji {
        ch: "🤒",
        name: "发烧",
        keywords: "sick thermometer 病",
        group: Group::Face,
    },
    Emoji {
        ch: "🤕",
        name: "受伤",
        keywords: "hurt 包扎",
        group: Group::Face,
    },
    Emoji {
        ch: "🤢",
        name: "恶心",
        keywords: "nausea 想吐",
        group: Group::Face,
    },
    Emoji {
        ch: "🤧",
        name: "打喷嚏",
        keywords: "sneeze",
        group: Group::Face,
    },
    Emoji {
        ch: "🥵",
        name: "热",
        keywords: "hot 热死",
        group: Group::Face,
    },
    Emoji {
        ch: "🥶",
        name: "冷",
        keywords: "cold 冻",
        group: Group::Face,
    },
    Emoji {
        ch: "🥴",
        name: "醉酒",
        keywords: "woozy 晕",
        group: Group::Face,
    },
    Emoji {
        ch: "😵",
        name: "晕倒",
        keywords: "dizzy 晕",
        group: Group::Face,
    },
    Emoji {
        ch: "🤯",
        name: "爆炸头",
        keywords: "mind blown 震惊",
        group: Group::Face,
    },
    Emoji {
        ch: "🫠",
        name: "融化",
        keywords: "melting 热",
        group: Group::Face,
    },
    Emoji {
        ch: "😇",
        name: "天使",
        keywords: "angel 善良",
        group: Group::Face,
    },
    Emoji {
        ch: "🥹",
        name: "感动",
        keywords: "holding tears 想哭",
        group: Group::Face,
    },
    Emoji {
        ch: "👋",
        name: "挥手",
        keywords: "wave 你好 再见",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤚",
        name: "举起手背",
        keywords: "raised back hand",
        group: Group::Hand,
    },
    Emoji {
        ch: "🖐️",
        name: "张开手",
        keywords: "hand 五指",
        group: Group::Hand,
    },
    Emoji {
        ch: "✋",
        name: "举手",
        keywords: "stop 停 掌",
        group: Group::Hand,
    },
    Emoji {
        ch: "🖖",
        name: "瓦肯举手",
        keywords: "vulcan",
        group: Group::Hand,
    },
    Emoji {
        ch: "🫰",
        name: "比心",
        keywords: "finger heart 爱",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤏",
        name: "一点点",
        keywords: "pinch 捏",
        group: Group::Hand,
    },
    Emoji {
        ch: "✌️",
        name: "胜利",
        keywords: "victory 耶",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤞",
        name: "交叉手指",
        keywords: "luck 好运",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤟",
        name: "爱你手势",
        keywords: "love you",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤘",
        name: "摇滚",
        keywords: "rock 金属",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤙",
        name: "打电话",
        keywords: "call me",
        group: Group::Hand,
    },
    Emoji {
        ch: "👈",
        name: "指左",
        keywords: "point left 左",
        group: Group::Hand,
    },
    Emoji {
        ch: "👉",
        name: "指右",
        keywords: "point right 右",
        group: Group::Hand,
    },
    Emoji {
        ch: "👆",
        name: "指上",
        keywords: "point up 上",
        group: Group::Hand,
    },
    Emoji {
        ch: "👇",
        name: "指下",
        keywords: "point down 下",
        group: Group::Hand,
    },
    Emoji {
        ch: "☝️",
        name: "食指朝上",
        keywords: "index up 一",
        group: Group::Hand,
    },
    Emoji {
        ch: "✊",
        name: "拳头",
        keywords: "fist 举起",
        group: Group::Hand,
    },
    Emoji {
        ch: "👊",
        name: "出拳",
        keywords: "punch 拳",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤛",
        name: "左向拳",
        keywords: "fist left",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤜",
        name: "右向拳",
        keywords: "fist right",
        group: Group::Hand,
    },
    Emoji {
        ch: "🙌",
        name: "举双手",
        keywords: "raised hands 欢呼",
        group: Group::Hand,
    },
    Emoji {
        ch: "👐",
        name: "张开双手",
        keywords: "open hands",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤲",
        name: "双手捧",
        keywords: "palms up",
        group: Group::Hand,
    },
    Emoji {
        ch: "✍️",
        name: "写字",
        keywords: "writing 签",
        group: Group::Hand,
    },
    Emoji {
        ch: "💅",
        name: "美甲",
        keywords: "nail 涂指甲",
        group: Group::Hand,
    },
    Emoji {
        ch: "🤳",
        name: "自拍",
        keywords: "selfie 拍照",
        group: Group::Hand,
    },
    Emoji {
        ch: "🫶",
        name: "比心双手",
        keywords: "heart hands",
        group: Group::Hand,
    },
    Emoji {
        ch: "👂",
        name: "耳朵",
        keywords: "ear 听",
        group: Group::Hand,
    },
    Emoji {
        ch: "👃",
        name: "鼻子",
        keywords: "nose 闻",
        group: Group::Hand,
    },
    Emoji {
        ch: "👄",
        name: "嘴唇",
        keywords: "lips 嘴",
        group: Group::Hand,
    },
    Emoji {
        ch: "👁️",
        name: "眼睛",
        keywords: "eye 看",
        group: Group::Hand,
    },
    Emoji {
        ch: "🧠",
        name: "大脑",
        keywords: "brain 思考",
        group: Group::Hand,
    },
    Emoji {
        ch: "🦵",
        name: "腿",
        keywords: "leg",
        group: Group::Hand,
    },
    Emoji {
        ch: "🦶",
        name: "脚",
        keywords: "foot",
        group: Group::Hand,
    },
    Emoji {
        ch: "👣",
        name: "脚印",
        keywords: "footprints",
        group: Group::Hand,
    },
    Emoji {
        ch: "🐶",
        name: "小狗",
        keywords: "dog 狗 汪",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐱",
        name: "小猫",
        keywords: "cat 猫 喵",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐭",
        name: "老鼠",
        keywords: "mouse 鼠",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐹",
        name: "仓鼠",
        keywords: "hamster",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐰",
        name: "兔子",
        keywords: "rabbit 兔",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦊",
        name: "狐狸",
        keywords: "fox",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐻",
        name: "熊",
        keywords: "bear",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐼",
        name: "熊猫",
        keywords: "panda",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐨",
        name: "考拉",
        keywords: "koala",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐯",
        name: "老虎",
        keywords: "tiger 虎",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦁",
        name: "狮子",
        keywords: "lion",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐮",
        name: "奶牛",
        keywords: "cow 牛",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐷",
        name: "猪",
        keywords: "pig 猪头",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐸",
        name: "青蛙",
        keywords: "frog 蛙",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐵",
        name: "猴子",
        keywords: "monkey 猴",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐔",
        name: "鸡",
        keywords: "chicken 鸡",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐧",
        name: "企鹅",
        keywords: "penguin",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐦",
        name: "鸟",
        keywords: "bird 鸟",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐤",
        name: "小鸡",
        keywords: "chick",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦆",
        name: "鸭子",
        keywords: "duck 鸭",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦅",
        name: "老鹰",
        keywords: "eagle 鹰",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦉",
        name: "猫头鹰",
        keywords: "owl 夜猫子",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦇",
        name: "蝙蝠",
        keywords: "bat",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐺",
        name: "狼",
        keywords: "wolf",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐗",
        name: "野猪",
        keywords: "boar",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐴",
        name: "马",
        keywords: "horse 马脸",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦄",
        name: "独角兽",
        keywords: "unicorn",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐝",
        name: "蜜蜂",
        keywords: "bee 蜂蜜",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐛",
        name: "毛毛虫",
        keywords: "bug 虫",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦋",
        name: "蝴蝶",
        keywords: "butterfly",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐌",
        name: "蜗牛",
        keywords: "snail 慢",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐞",
        name: "瓢虫",
        keywords: "ladybug",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐢",
        name: "乌龟",
        keywords: "turtle 龟",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐍",
        name: "蛇",
        keywords: "snake",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐙",
        name: "章鱼",
        keywords: "octopus",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦑",
        name: "鱿鱼",
        keywords: "squid",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦀",
        name: "螃蟹",
        keywords: "crab 蟹",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐠",
        name: "热带鱼",
        keywords: "tropical fish",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐟",
        name: "鱼",
        keywords: "fish",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐬",
        name: "海豚",
        keywords: "dolphin",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐳",
        name: "鲸鱼",
        keywords: "whale",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦈",
        name: "鲨鱼",
        keywords: "shark",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐊",
        name: "鳄鱼",
        keywords: "crocodile",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐘",
        name: "大象",
        keywords: "elephant",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦒",
        name: "长颈鹿",
        keywords: "giraffe",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐑",
        name: "绵羊",
        keywords: "sheep 羊",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐐",
        name: "山羊",
        keywords: "goat",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐓",
        name: "公鸡",
        keywords: "rooster",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦃",
        name: "火鸡",
        keywords: "turkey",
        group: Group::Animal,
    },
    Emoji {
        ch: "🕊️",
        name: "和平鸽",
        keywords: "dove peace 和平",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦜",
        name: "鹦鹉",
        keywords: "parrot",
        group: Group::Animal,
    },
    Emoji {
        ch: "🐡",
        name: "河豚",
        keywords: "puffer",
        group: Group::Animal,
    },
    Emoji {
        ch: "🦔",
        name: "刺猬",
        keywords: "hedgehog",
        group: Group::Animal,
    },
    Emoji {
        ch: "🍎",
        name: "苹果",
        keywords: "apple",
        group: Group::Food,
    },
    Emoji {
        ch: "🍐",
        name: "梨",
        keywords: "pear",
        group: Group::Food,
    },
    Emoji {
        ch: "🍊",
        name: "橘子",
        keywords: "orange 橙",
        group: Group::Food,
    },
    Emoji {
        ch: "🍋",
        name: "柠檬",
        keywords: "lemon",
        group: Group::Food,
    },
    Emoji {
        ch: "🍌",
        name: "香蕉",
        keywords: "banana",
        group: Group::Food,
    },
    Emoji {
        ch: "🍉",
        name: "西瓜",
        keywords: "watermelon",
        group: Group::Food,
    },
    Emoji {
        ch: "🍇",
        name: "葡萄",
        keywords: "grapes",
        group: Group::Food,
    },
    Emoji {
        ch: "🍓",
        name: "草莓",
        keywords: "strawberry",
        group: Group::Food,
    },
    Emoji {
        ch: "🍒",
        name: "樱桃",
        keywords: "cherry",
        group: Group::Food,
    },
    Emoji {
        ch: "🍑",
        name: "桃子",
        keywords: "peach",
        group: Group::Food,
    },
    Emoji {
        ch: "🥭",
        name: "芒果",
        keywords: "mango",
        group: Group::Food,
    },
    Emoji {
        ch: "🍍",
        name: "菠萝",
        keywords: "pineapple",
        group: Group::Food,
    },
    Emoji {
        ch: "🥥",
        name: "椰子",
        keywords: "coconut",
        group: Group::Food,
    },
    Emoji {
        ch: "🥝",
        name: "猕猴桃",
        keywords: "kiwi",
        group: Group::Food,
    },
    Emoji {
        ch: "🍅",
        name: "番茄",
        keywords: "tomato 西红柿",
        group: Group::Food,
    },
    Emoji {
        ch: "🥑",
        name: "牛油果",
        keywords: "avocado",
        group: Group::Food,
    },
    Emoji {
        ch: "🥦",
        name: "西兰花",
        keywords: "broccoli",
        group: Group::Food,
    },
    Emoji {
        ch: "🥬",
        name: "生菜",
        keywords: "lettuce 菜",
        group: Group::Food,
    },
    Emoji {
        ch: "🥒",
        name: "黄瓜",
        keywords: "cucumber",
        group: Group::Food,
    },
    Emoji {
        ch: "🌽",
        name: "玉米",
        keywords: "corn",
        group: Group::Food,
    },
    Emoji {
        ch: "🍄",
        name: "蘑菇",
        keywords: "mushroom",
        group: Group::Food,
    },
    Emoji {
        ch: "🥕",
        name: "胡萝卜",
        keywords: "carrot",
        group: Group::Food,
    },
    Emoji {
        ch: "🍞",
        name: "面包",
        keywords: "bread",
        group: Group::Food,
    },
    Emoji {
        ch: "🥐",
        name: "牛角包",
        keywords: "croissant",
        group: Group::Food,
    },
    Emoji {
        ch: "🥖",
        name: "法棍",
        keywords: "baguette",
        group: Group::Food,
    },
    Emoji {
        ch: "🧀",
        name: "奶酪",
        keywords: "cheese",
        group: Group::Food,
    },
    Emoji {
        ch: "🥚",
        name: "鸡蛋",
        keywords: "egg",
        group: Group::Food,
    },
    Emoji {
        ch: "🍳",
        name: "煎蛋",
        keywords: "fried egg 煎锅",
        group: Group::Food,
    },
    Emoji {
        ch: "🥞",
        name: "松饼",
        keywords: "pancake",
        group: Group::Food,
    },
    Emoji {
        ch: "🥓",
        name: "培根",
        keywords: "bacon",
        group: Group::Food,
    },
    Emoji {
        ch: "🍔",
        name: "汉堡",
        keywords: "burger",
        group: Group::Food,
    },
    Emoji {
        ch: "🍟",
        name: "薯条",
        keywords: "fries",
        group: Group::Food,
    },
    Emoji {
        ch: "🍕",
        name: "披萨",
        keywords: "pizza",
        group: Group::Food,
    },
    Emoji {
        ch: "🌭",
        name: "热狗",
        keywords: "hotdog",
        group: Group::Food,
    },
    Emoji {
        ch: "🥪",
        name: "三明治",
        keywords: "sandwich",
        group: Group::Food,
    },
    Emoji {
        ch: "🌮",
        name: "塔可",
        keywords: "taco",
        group: Group::Food,
    },
    Emoji {
        ch: "🌯",
        name: "卷饼",
        keywords: "burrito",
        group: Group::Food,
    },
    Emoji {
        ch: "🍜",
        name: "拉面",
        keywords: "ramen noodle 面",
        group: Group::Food,
    },
    Emoji {
        ch: "🍣",
        name: "寿司",
        keywords: "sushi",
        group: Group::Food,
    },
    Emoji {
        ch: "🍱",
        name: "便当",
        keywords: "bento",
        group: Group::Food,
    },
    Emoji {
        ch: "🍚",
        name: "米饭",
        keywords: "rice 饭",
        group: Group::Food,
    },
    Emoji {
        ch: "🍛",
        name: "咖喱饭",
        keywords: "curry",
        group: Group::Food,
    },
    Emoji {
        ch: "🍝",
        name: "意面",
        keywords: "pasta 意粉",
        group: Group::Food,
    },
    Emoji {
        ch: "🍦",
        name: "冰淇淋",
        keywords: "ice cream",
        group: Group::Food,
    },
    Emoji {
        ch: "🍩",
        name: "甜甜圈",
        keywords: "donut",
        group: Group::Food,
    },
    Emoji {
        ch: "🍪",
        name: "曲奇",
        keywords: "cookie",
        group: Group::Food,
    },
    Emoji {
        ch: "🎂",
        name: "生日蛋糕",
        keywords: "birthday cake 蛋糕",
        group: Group::Food,
    },
    Emoji {
        ch: "🍰",
        name: "蛋糕",
        keywords: "cake",
        group: Group::Food,
    },
    Emoji {
        ch: "🍫",
        name: "巧克力",
        keywords: "chocolate",
        group: Group::Food,
    },
    Emoji {
        ch: "🍬",
        name: "糖果",
        keywords: "candy 糖",
        group: Group::Food,
    },
    Emoji {
        ch: "🍭",
        name: "棒棒糖",
        keywords: "lollipop",
        group: Group::Food,
    },
    Emoji {
        ch: "☕",
        name: "咖啡",
        keywords: "coffee 热饮",
        group: Group::Food,
    },
    Emoji {
        ch: "🍵",
        name: "茶",
        keywords: "tea 绿茶",
        group: Group::Food,
    },
    Emoji {
        ch: "🧋",
        name: "奶茶",
        keywords: "bubble tea",
        group: Group::Food,
    },
    Emoji {
        ch: "🍺",
        name: "啤酒",
        keywords: "beer",
        group: Group::Food,
    },
    Emoji {
        ch: "🍷",
        name: "红酒",
        keywords: "wine",
        group: Group::Food,
    },
    Emoji {
        ch: "🥂",
        name: "干杯",
        keywords: "cheers 碰杯",
        group: Group::Food,
    },
    Emoji {
        ch: "🚗",
        name: "汽车",
        keywords: "car 车",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚕",
        name: "出租车",
        keywords: "taxi",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚙",
        name: "越野车",
        keywords: "suv",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚌",
        name: "公交车",
        keywords: "bus 巴士",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚎",
        name: "无轨电车",
        keywords: "trolleybus",
        group: Group::Travel,
    },
    Emoji {
        ch: "🏎️",
        name: "赛车",
        keywords: "racing car",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚓",
        name: "警车",
        keywords: "police",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚑",
        name: "救护车",
        keywords: "ambulance",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚒",
        name: "消防车",
        keywords: "fire engine",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚐",
        name: "面包车",
        keywords: "van",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚚",
        name: "货车",
        keywords: "truck",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚛",
        name: "卡车",
        keywords: "lorry",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚜",
        name: "拖拉机",
        keywords: "tractor",
        group: Group::Travel,
    },
    Emoji {
        ch: "🛴",
        name: "滑板车",
        keywords: "scooter",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚲",
        name: "自行车",
        keywords: "bike bicycle",
        group: Group::Travel,
    },
    Emoji {
        ch: "🛵",
        name: "踏板摩托车",
        keywords: "motor scooter",
        group: Group::Travel,
    },
    Emoji {
        ch: "🏍️",
        name: "摩托车",
        keywords: "motorcycle",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚨",
        name: "警灯",
        keywords: "alarm 警笛",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚍",
        name: "公共汽车",
        keywords: "bus",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚄",
        name: "高铁",
        keywords: "bullet train",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚅",
        name: "动车",
        keywords: "train",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚆",
        name: "火车",
        keywords: "train",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚇",
        name: "地铁",
        keywords: "metro subway",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚈",
        name: "轻轨",
        keywords: "light rail",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚉",
        name: "车站",
        keywords: "station",
        group: Group::Travel,
    },
    Emoji {
        ch: "✈️",
        name: "飞机",
        keywords: "airplane flight",
        group: Group::Travel,
    },
    Emoji {
        ch: "🛫",
        name: "起飞",
        keywords: "departure",
        group: Group::Travel,
    },
    Emoji {
        ch: "🛬",
        name: "降落",
        keywords: "arrival",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚁",
        name: "直升机",
        keywords: "helicopter",
        group: Group::Travel,
    },
    Emoji {
        ch: "🛸",
        name: "飞碟",
        keywords: "ufo",
        group: Group::Travel,
    },
    Emoji {
        ch: "⛵",
        name: "帆船",
        keywords: "sailboat",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚤",
        name: "快艇",
        keywords: "speedboat",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚢",
        name: "轮船",
        keywords: "ship 船",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚂",
        name: "蒸汽火车",
        keywords: "locomotive",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚠",
        name: "缆车",
        keywords: "cable car",
        group: Group::Travel,
    },
    Emoji {
        ch: "🚡",
        name: "吊椅",
        keywords: "gondola",
        group: Group::Travel,
    },
    Emoji {
        ch: "🛶",
        name: "独木舟",
        keywords: "canoe",
        group: Group::Travel,
    },
    Emoji {
        ch: "📱",
        name: "手机",
        keywords: "phone mobile 智能手机",
        group: Group::Object,
    },
    Emoji {
        ch: "💻",
        name: "笔记本电脑",
        keywords: "laptop computer 电脑",
        group: Group::Object,
    },
    Emoji {
        ch: "⌨️",
        name: "键盘",
        keywords: "keyboard",
        group: Group::Object,
    },
    Emoji {
        ch: "🖥️",
        name: "台式电脑",
        keywords: "desktop 显示器",
        group: Group::Object,
    },
    Emoji {
        ch: "🖨️",
        name: "打印机",
        keywords: "printer",
        group: Group::Object,
    },
    Emoji {
        ch: "🖱️",
        name: "鼠标",
        keywords: "mouse",
        group: Group::Object,
    },
    Emoji {
        ch: "💾",
        name: "软盘",
        keywords: "floppy save 保存",
        group: Group::Object,
    },
    Emoji {
        ch: "💿",
        name: "光盘",
        keywords: "cd disc",
        group: Group::Object,
    },
    Emoji {
        ch: "📷",
        name: "相机",
        keywords: "camera 拍照",
        group: Group::Object,
    },
    Emoji {
        ch: "📹",
        name: "摄像机",
        keywords: "video camera",
        group: Group::Object,
    },
    Emoji {
        ch: "🎥",
        name: "电影摄影机",
        keywords: "movie camera",
        group: Group::Object,
    },
    Emoji {
        ch: "📺",
        name: "电视",
        keywords: "tv television",
        group: Group::Object,
    },
    Emoji {
        ch: "📻",
        name: "收音机",
        keywords: "radio",
        group: Group::Object,
    },
    Emoji {
        ch: "🎧",
        name: "耳机",
        keywords: "headphone 耳机",
        group: Group::Object,
    },
    Emoji {
        ch: "🎤",
        name: "麦克风",
        keywords: "microphone 话筒",
        group: Group::Object,
    },
    Emoji {
        ch: "🎸",
        name: "吉他",
        keywords: "guitar",
        group: Group::Object,
    },
    Emoji {
        ch: "🎹",
        name: "钢琴",
        keywords: "piano 琴键",
        group: Group::Object,
    },
    Emoji {
        ch: "🎺",
        name: "小号",
        keywords: "trumpet",
        group: Group::Object,
    },
    Emoji {
        ch: "🥁",
        name: "鼓",
        keywords: "drum",
        group: Group::Object,
    },
    Emoji {
        ch: "📦",
        name: "箱子",
        keywords: "box package 包裹",
        group: Group::Object,
    },
    Emoji {
        ch: "📮",
        name: "邮筒",
        keywords: "postbox",
        group: Group::Object,
    },
    Emoji {
        ch: "📬",
        name: "邮箱",
        keywords: "mailbox 邮箱",
        group: Group::Object,
    },
    Emoji {
        ch: "📝",
        name: "备忘录",
        keywords: "memo 笔记",
        group: Group::Object,
    },
    Emoji {
        ch: "✏️",
        name: "铅笔",
        keywords: "pencil",
        group: Group::Object,
    },
    Emoji {
        ch: "🖊️",
        name: "圆珠笔",
        keywords: "pen",
        group: Group::Object,
    },
    Emoji {
        ch: "📚",
        name: "书本",
        keywords: "books 书",
        group: Group::Object,
    },
    Emoji {
        ch: "📖",
        name: "打开的书",
        keywords: "book open 读",
        group: Group::Object,
    },
    Emoji {
        ch: "🔒",
        name: "锁",
        keywords: "lock 上锁",
        group: Group::Object,
    },
    Emoji {
        ch: "🔑",
        name: "钥匙",
        keywords: "key",
        group: Group::Object,
    },
    Emoji {
        ch: "🔨",
        name: "锤子",
        keywords: "hammer",
        group: Group::Object,
    },
    Emoji {
        ch: "🔧",
        name: "扳手",
        keywords: "wrench 工具",
        group: Group::Object,
    },
    Emoji {
        ch: "⚙️",
        name: "齿轮",
        keywords: "gear 设置",
        group: Group::Object,
    },
    Emoji {
        ch: "🧲",
        name: "磁铁",
        keywords: "magnet",
        group: Group::Object,
    },
    Emoji {
        ch: "💰",
        name: "钱袋",
        keywords: "money bag 钱",
        group: Group::Object,
    },
    Emoji {
        ch: "💳",
        name: "银行卡",
        keywords: "credit card 信用卡",
        group: Group::Object,
    },
    Emoji {
        ch: "💎",
        name: "宝石",
        keywords: "gem diamond 钻石",
        group: Group::Object,
    },
    Emoji {
        ch: "🔋",
        name: "电池",
        keywords: "battery",
        group: Group::Object,
    },
    Emoji {
        ch: "🔌",
        name: "插头",
        keywords: "plug 插座",
        group: Group::Object,
    },
    Emoji {
        ch: "🕯️",
        name: "蜡烛",
        keywords: "candle",
        group: Group::Object,
    },
    Emoji {
        ch: "🧪",
        name: "试管",
        keywords: "test tube 实验",
        group: Group::Object,
    },
    Emoji {
        ch: "🔬",
        name: "显微镜",
        keywords: "microscope",
        group: Group::Object,
    },
    Emoji {
        ch: "🔭",
        name: "望远镜",
        keywords: "telescope",
        group: Group::Object,
    },
    Emoji {
        ch: "💊",
        name: "药丸",
        keywords: "pill 药",
        group: Group::Object,
    },
    Emoji {
        ch: "🩹",
        name: "创可贴",
        keywords: "bandage",
        group: Group::Object,
    },
    Emoji {
        ch: "🚪",
        name: "门",
        keywords: "door",
        group: Group::Object,
    },
    Emoji {
        ch: "🪑",
        name: "椅子",
        keywords: "chair",
        group: Group::Object,
    },
    Emoji {
        ch: "🛏️",
        name: "床",
        keywords: "bed",
        group: Group::Object,
    },
    Emoji {
        ch: "🧹",
        name: "扫帚",
        keywords: "broom 打扫",
        group: Group::Object,
    },
    Emoji {
        ch: "🧺",
        name: "篮子",
        keywords: "basket",
        group: Group::Object,
    },
    Emoji {
        ch: "🛒",
        name: "购物车",
        keywords: "shopping cart",
        group: Group::Object,
    },
    Emoji {
        ch: "🎁",
        name: "礼物",
        keywords: "gift 礼品",
        group: Group::Object,
    },
    Emoji {
        ch: "🎈",
        name: "气球",
        keywords: "balloon",
        group: Group::Object,
    },
    Emoji {
        ch: "🎀",
        name: "蝴蝶结",
        keywords: "ribbon 丝带",
        group: Group::Object,
    },
    Emoji {
        ch: "🏆",
        name: "奖杯",
        keywords: "trophy 冠军",
        group: Group::Object,
    },
    Emoji {
        ch: "🥇",
        name: "金牌",
        keywords: "gold medal 第一",
        group: Group::Object,
    },
    Emoji {
        ch: "🧡",
        name: "橙心",
        keywords: "orange heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "💛",
        name: "黄心",
        keywords: "yellow heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "💚",
        name: "绿心",
        keywords: "green heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "💙",
        name: "蓝心",
        keywords: "blue heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "💜",
        name: "紫心",
        keywords: "purple heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🖤",
        name: "黑心",
        keywords: "black heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🤍",
        name: "白心",
        keywords: "white heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🤎",
        name: "棕心",
        keywords: "brown heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "💔",
        name: "心碎",
        keywords: "broken heart",
        group: Group::Symbol,
    },
    Emoji {
        ch: "💕",
        name: "双心",
        keywords: "two hearts",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⭕",
        name: "圆圈",
        keywords: "circle 圈",
        group: Group::Symbol,
    },
    Emoji {
        ch: "❓",
        name: "问号",
        keywords: "question 疑问",
        group: Group::Symbol,
    },
    Emoji {
        ch: "❗",
        name: "感叹号",
        keywords: "exclamation 注意",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⚠️",
        name: "警告",
        keywords: "warning 提醒",
        group: Group::Symbol,
    },
    Emoji {
        ch: "♻️",
        name: "回收",
        keywords: "recycle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔰",
        name: "新手",
        keywords: "beginner",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔱",
        name: "三叉戟",
        keywords: "trident",
        group: Group::Symbol,
    },
    Emoji {
        ch: "📶",
        name: "信号",
        keywords: "signal 信号格",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🆕",
        name: "新",
        keywords: "new 新的",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🆓",
        name: "免费",
        keywords: "free",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🆗",
        name: "好的",
        keywords: "ok",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🆙",
        name: "向上",
        keywords: "up",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🆒",
        name: "酷",
        keywords: "cool",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🆘",
        name: "求救",
        keywords: "sos 救援",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔴",
        name: "红圆",
        keywords: "red circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🟠",
        name: "橙圆",
        keywords: "orange circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🟡",
        name: "黄圆",
        keywords: "yellow circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🟢",
        name: "绿圆",
        keywords: "green circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔵",
        name: "蓝圆",
        keywords: "blue circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🟣",
        name: "紫圆",
        keywords: "purple circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⚫",
        name: "黑圆",
        keywords: "black circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⚪",
        name: "白圆",
        keywords: "white circle",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⬛",
        name: "黑方块",
        keywords: "black square",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⬜",
        name: "白方块",
        keywords: "white square",
        group: Group::Symbol,
    },
    Emoji {
        ch: "▶️",
        name: "播放",
        keywords: "play",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⏸️",
        name: "暂停",
        keywords: "pause",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⏹️",
        name: "停止",
        keywords: "stop",
        group: Group::Symbol,
    },
    Emoji {
        ch: "⏺️",
        name: "录制",
        keywords: "record",
        group: Group::Symbol,
    },
    Emoji {
        ch: "➕",
        name: "加号",
        keywords: "plus add 加",
        group: Group::Symbol,
    },
    Emoji {
        ch: "➖",
        name: "减号",
        keywords: "minus 减",
        group: Group::Symbol,
    },
    Emoji {
        ch: "➗",
        name: "除号",
        keywords: "divide 除",
        group: Group::Symbol,
    },
    Emoji {
        ch: "✖️",
        name: "乘号",
        keywords: "multiply 乘",
        group: Group::Symbol,
    },
    Emoji {
        ch: "™️",
        name: "商标",
        keywords: "trademark",
        group: Group::Symbol,
    },
    Emoji {
        ch: "©️",
        name: "版权",
        keywords: "copyright",
        group: Group::Symbol,
    },
    Emoji {
        ch: "®️",
        name: "注册商标",
        keywords: "registered",
        group: Group::Symbol,
    },
    Emoji {
        ch: "〰️",
        name: "波浪线",
        keywords: "wavy",
        group: Group::Symbol,
    },
    Emoji {
        ch: "💠",
        name: "钻石形",
        keywords: "diamond 菱形",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔺",
        name: "红色三角",
        keywords: "triangle 三角",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔻",
        name: "红色倒三角",
        keywords: "triangle down",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔶",
        name: "橙色菱形",
        keywords: "diamond",
        group: Group::Symbol,
    },
    Emoji {
        ch: "🔷",
        name: "蓝色菱形",
        keywords: "diamond",
        group: Group::Symbol,
    },
];

/// 码点列表：每个 Unicode 标量值一个。
pub fn code_points(text: &str) -> Vec<u32> {
    text.chars().map(|c| c as u32).collect()
}

/// 把码点格式化成 `U+1F600` 的样子。
pub fn format_code_points(text: &str) -> String {
    code_points(text)
        .iter()
        .map(|cp| format!("U+{cp:04X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// UTF-16 码元序列（非 BMP 字符会拆成符号对）。
pub fn utf16_units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// 是否包含 UTF-16 代理对（即字符在基本平面之外）。
pub fn has_surrogate_pair(text: &str) -> bool {
    utf16_units(text)
        .iter()
        .any(|unit| (0xD800..=0xDFFF).contains(unit))
}

/// 把 UTF-16 码元格式化成大写十六进制，如 `D83D DE00`。
pub fn format_utf16(text: &str) -> String {
    utf16_units(text)
        .iter()
        .map(|unit| format!("{unit:04X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 一行说明：码点，并在有代理对时附上代理对。
pub fn describe(text: &str) -> String {
    let cps = format_code_points(text);
    if has_surrogate_pair(text) {
        format!("{cps} · 代理对 {}", format_utf16(text))
    } else {
        cps
    }
}

/// 按关键词筛选，返回命中的下标：query 为空返回全部；否则名称、关键词或字符本身任一命中。
pub fn search_indices(query: &str, group: Option<Group>) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    EMOJIS
        .iter()
        .enumerate()
        .filter(|(_, item)| match group {
            Some(g) => item.group == g,
            None => true,
        })
        .filter(|(_, item)| {
            if needle.is_empty() {
                return true;
            }
            item.ch == needle
                || item.name.to_lowercase().contains(&needle)
                || item.keywords.to_lowercase().contains(&needle)
        })
        .map(|(index, _)| index)
        .collect()
}

/// 按关键词筛选，返回命中的条目。
#[allow(dead_code)] // 提供给单测与后续复用；界面走 search_indices。
pub fn search(query: &str, group: Option<Group>) -> Vec<&'static Emoji> {
    search_indices(query, group)
        .into_iter()
        .map(|index| &EMOJIS[index])
        .collect()
}

/// 页面状态。
pub struct EmojiPage {
    query: String,
    group: Option<Group>,
    visible: Vec<usize>,
    selected: Option<usize>,
    copied: bool,
}

impl EmojiPage {
    /// 新建页面：显示全部 emoji。
    pub fn new() -> Self {
        let visible: Vec<usize> = (0..EMOJIS.len()).collect();
        Self {
            query: String::new(),
            group: None,
            visible,
            selected: None,
            copied: false,
        }
    }

    /// 按当前搜索词与分组重算可见列表。
    fn refilter(&mut self) {
        self.visible = search_indices(&self.query, self.group);
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut refilter = false;
        let mut clicked: Option<usize> = None;

        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("搜索").text_size(font_px(10.0)).text_color(t.muted);
                if ui
                    .text_input(&mut self.query)
                    .w(260.0)
                    .placeholder("按名称或关键词搜索，如 笑 / heart")
                    .response()
                    .changed()
                {
                    refilter = true;
                }
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!("共 {} 个 · 当前 {} 个", EMOJIS.len(), self.visible.len()),
                );
            });

            ui.flow().w_fill().gap(6).children(|ui| {
                if chip(ui, t, "全部", self.group.is_none()) {
                    self.group = None;
                    refilter = true;
                }
                for group in Group::ALL {
                    if chip(ui, t, group.label(), self.group == Some(group)) {
                        self.group = Some(group);
                        refilter = true;
                    }
                }
            });

            if let Some(index) = self.selected {
                let item = &EMOJIS[index];
                t.card(
                    ui.row().w_fill().items_center().gap(10).px(10).py(6),
                    t.radius_md,
                )
                .children(|ui| {
                    ui.text(item.ch).text_size(font_px(20.0)).text_color(t.text);
                    ui.column().gap(1).children(|ui| {
                        ui.text(format!("{} · {}", item.name, item.group.label()))
                            .text_size(font_px(11.0))
                            .text_color(t.text);
                        ui.text(describe(item.ch))
                            .text_size(font_px(9.0))
                            .text_color(t.muted)
                            .mono();
                    });
                    ui.spacer();
                    if ui.button("复制此 emoji").small().clicked() {
                        ui.copy_text(item.ch);
                    }
                    if self.copied {
                        ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                    }
                });
            } else {
                note(
                    ui,
                    t,
                    "点击任意 emoji 复制到剪贴板，并在此查看码点与代理对。",
                );
            }

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.flow().w_fill().gap(4).children(|ui| {
                    for index in &self.visible {
                        let item = &EMOJIS[*index];
                        let (_, resp) = ui
                            .column()
                            .w(52.0)
                            .items_center()
                            .py(4)
                            .rounded(t.radius_md)
                            .hover(|s| s.bg(t.hover))
                            .children_with_response(|ui| {
                                ui.text(item.ch).text_size(font_px(20.0)).text_color(t.text);
                                ui.text(format!("{:X}", code_points(item.ch)[0]))
                                    .text_size(font_px(7.0))
                                    .text_color(t.muted)
                                    .mono();
                            });
                        if resp.clicked() {
                            clicked = Some(*index);
                        }
                    }
                });
            });
        });

        if refilter {
            self.refilter();
            ui.request_repaint();
        }
        if let Some(index) = clicked {
            self.selected = Some(index);
            self.copied = true;
            ui.copy_text(EMOJIS[index].ch);
            ui.request_repaint();
        }
    }
}

impl Page for EmojiPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

/// 页面工厂。
pub fn page() -> Box<dyn Page> {
    Box::new(EmojiPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_at_least_two_hundred_unique_entries() {
        assert!(EMOJIS.len() >= 200, "内置 emoji 不足 200：{}", EMOJIS.len());
        let mut chars: Vec<&str> = EMOJIS.iter().map(|item| item.ch).collect();
        chars.sort_unstable();
        chars.dedup();
        assert_eq!(chars.len(), EMOJIS.len(), "存在重复的 emoji 条目");
        for group in Group::ALL {
            assert!(
                EMOJIS.iter().any(|item| item.group == group),
                "空分组：{group:?}"
            );
        }
    }

    #[test]
    fn formats_code_points_and_surrogate_pairs() {
        assert_eq!(code_points("😀"), vec![0x1F600]);
        assert_eq!(format_code_points("😀"), "U+1F600");
        assert_eq!(format_utf16("😀"), "D83D DE00");
        assert!(has_surrogate_pair("😀"));
        assert_eq!(describe("😀"), "U+1F600 · 代理对 D83D DE00");
        assert_eq!(code_points("A"), vec![0x41]);
        assert!(!has_surrogate_pair("A"));
        assert_eq!(format_code_points("❤️"), "U+2764 U+FE0F");
    }

    #[test]
    fn search_matches_name_keyword_and_group() {
        assert!(search("", None).len() == EMOJIS.len());
        let laughs = search("笑", None);
        assert!(!laughs.is_empty());
        assert!(laughs.iter().any(|item| item.ch == "😄" || item.ch == "😀"));
        assert!(search("heart", None).iter().any(|item| item.ch == "❤️"));
        let animals = search("", Some(Group::Animal));
        assert!(animals.iter().all(|item| item.group == Group::Animal));
        assert!(search("不存在的词", None).is_empty());
    }
}
