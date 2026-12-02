//! First-encounter offer matching. All rectangles use the same coordinate space.
//! The Windows runner revalidates the returned evidence before dispatching.
use crate::model::{RectBox, UiNode, WindowSnapshot};

#[derive(Clone, Debug)]
pub struct OcrLine {
    pub text: String,
    pub bounds: RectBox,
    /// Tesseract's word/line confidence on a 0..100 scale.
    pub confidence: f32,
}

pub struct GrayFrame<'a> {
    pub bounds: RectBox,
    pub width: usize,
    pub height: usize,
    pub pixels: &'a [u8],
}

#[derive(Clone, Debug)]
pub struct OfferMatch {
    pub heading: String,
    pub dismiss: String,
    pub anchor: RectBox,
    pub target: RectBox,
    pub card: Option<RectBox>,
    pub node_index: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ExitLabel {
    Close,
    Decline,
}

// Each expression describes an offer. Product names or "VIP" alone are not evidence.
const HEADINGS: &[&str] = &[
    "开通超级会员",
    "开通svip",
    "开通vip会员",
    "开通vip",
    "开通会员",
    "升级超级会员",
    "升级至超级会员",
    "升级为超级会员",
    "升级到超级会员",
    "升级为会员",
    "升级至会员",
    "升级会员",
    "续费超级会员",
    "升级至专业版",
    "升级到专业版",
    "升级专业版",
    "升级高级版",
    "升级商业版",
    "升级至商业版",
    "升级到商业版",
    "升级企业版",
    "升级至企业版",
    "升级到企业版",
    "开通专业版",
    "开通商业版",
    "开通企业版",
    "续费会员",
    "免费试用专业版",
    "免费试用高级版",
    "限时免费试用",
    "会员专享特惠",
    "会员限时特惠",
    "会员专属优惠",
    "会员专享优惠",
    "限时特惠",
    "限时优惠",
    "首月特惠",
    "限时折扣",
    "新客专享优惠",
    "超级会员限时",
    "领取会员试用",
    "upgradetopremium",
    "upgradetopro",
    "upgradetovip",
    "getpremium",
    "trypremiumforfree",
    "startyourfreetrial",
    "startafreetrial",
    "limitedtimeoffer",
    "limitedtimepromotion",
    "unlockpremium",
    "specialofferforyou",
];

const DECLINES: &[&str] = &[
    "暂不开通",
    "暂不开通会员",
    "暂不开启",
    "暂不升级",
    "暂不购买",
    "暂不续费",
    "暂不需要",
    "暂时不用",
    "暂时不需要",
    "以后再说",
    "下次再说",
    "下次再看",
    "暂不体验",
    "放弃优惠",
    "放弃福利",
    "不了谢谢",
    "跳过广告",
    "关闭广告",
    "关闭推广",
    "nothanks",
    "nothankyou",
    "notnow",
    "maybelater",
    "nottoday",
    "skipoffer",
    "skipad",
    "dismissad",
    "closeoffer",
    "continuetofreeversion",
    "continuewithfreeversion",
];

const SUPPORT: &[&str] = &[
    "立即开通",
    "立即升级",
    "立即领取",
    "立即抢购",
    "立即体验",
    "立即续费",
    "立即试用",
    "免费试用",
    "立即订阅",
    "专属权益",
    "会员特权",
    "会员专享",
    "升级会员可",
    "更多存储空间",
    "会员立减",
    "会员立享",
    "限时领取",
    "会员仅需",
    "折优惠",
    "限时免费",
    "首月仅",
    "specialprice",
    "unlockmorestorage",
    "morestorage",
    "premiumbenefits",
    "permonth",
    "starttrial",
    "startfreetrial",
    "claimoffer",
    "getoffer",
    "subscribenow",
    "upgradenow",
    "tryforfree",
    "tryitfree",
    "unlockallfeatures",
];

const SENSITIVE: &[&str] = &[
    "确认付款",
    "确认支付",
    "支付密码",
    "确认订单",
    "提交订单",
    "确认转账",
    "支付订单",
    "确认扣款",
    "取消订阅",
    "取消自动续费",
    "是否保存",
    "保存更改",
    "永久删除",
    "彻底删除",
    "确认删除",
    "确认注销",
    "清空回收站",
    "放弃更改",
    "验证码",
    "输入密码",
    "转账金额",
    "confirmpayment",
    "placeorder",
    "confirmorder",
    "cancelmysubscription",
    "cancelsubscription",
    "unsavedchanges",
    "savechanges",
    "permanentlydelete",
    "confirmdelete",
    "verificationcode",
    "enterpassword",
];

const NARRATIVE: &[&str] = &[
    "聊天记录",
    "消息记录",
    "示例文案",
    "操作教程",
    "使用教程",
    "使用说明",
    "聊天内容",
    "搜索结果",
    "如何开通",
    "如何升级",
    "广告示例",
    "讨论开通",
    "会员攻略",
    "对话记录",
    "阅读本文",
    "本文介绍",
    "clickthebutton",
    "sampletext",
    "chathistory",
    "searchresults",
    "howtoupgrade",
    "howtosubscribe",
];

fn folded(text: &str) -> String {
    text.chars()
        .filter_map(|mut c| {
            if ('！'..='～').contains(&c) {
                c = char::from_u32(c as u32 - 0xfee0)?;
            }
            match c {
                c if c.is_whitespace() => None,
                '\u{200b}' | '\u{feff}' | ',' | '，' | '!' | '。' | '·' => None,
                _ => Some(c.to_ascii_lowercase()),
            }
        })
        .collect()
}

// Tesseract separates Chinese words, although adjacent ideographs in a Windows
// label are normally contiguous. Display cleanup is separate from matching.
fn display_ocr(text: &str) -> String {
    fn han(c: char) -> bool {
        matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x2fa1f)
    }
    let mut result = String::with_capacity(text.len());
    let mut whitespace = String::new();
    let mut previous_han = false;
    for c in text.trim().chars() {
        if c.is_whitespace() {
            whitespace.push(c);
            continue;
        }
        if !(previous_han && han(c)) {
            result.push_str(&whitespace);
        }
        whitespace.clear();
        result.push(c);
        previous_han = han(c);
    }
    result
}

fn mentions(text: &str, values: &[&str]) -> bool {
    values.iter().any(|value| text.contains(value))
}

fn editorial(text: &str) -> bool {
    mentions(
        text,
        &[
            "教程",
            "教学",
            "文档",
            "攻略",
            "方法",
            "步骤",
            "示范",
            "示例",
            "笔记",
            "讨论",
            "说明",
            "讲解",
            "截图",
            "是什么意思",
            "如何",
            "问题",
            "教学",
            "tutorial",
            "guide",
            "walkthrough",
            "howto",
            "article",
            "documentation",
            "screenshot",
            "example",
            "instructions",
            "discussion",
            "notesabout",
        ],
    )
}

fn is_heading(text: &str) -> bool {
    if text.chars().count() > 60
        || editorial(text)
        || text.contains(['「', '」', '“', '”', '"', '?', '《', '》', '/', '\\', '@'])
        || mentions(
            text,
            &[
                ".pdf",
                ".doc",
                ".txt",
                ".png",
                ".jpg",
                ".ppt",
                ".zip",
                ".mp4",
                ".html",
                ".md",
                "http",
                "示例",
                "示范",
                "收据",
                "付款成功",
                "交易记录",
                "发票",
                "invoice",
                "receipt",
                "billinghistory",
            ],
        )
    {
        return false;
    }
    HEADINGS.iter().any(|phrase| {
        let Some((prefix, _)) = text.split_once(phrase) else {
            return false;
        };
        // Keep imperative headings and short brand prefixes, reject sentences mentioning one.
        prefix.is_empty()
            || [
                "立即",
                "现在",
                "立刻",
                "马上",
                "限时",
                "新人",
                "新客",
                "专属",
                "新人专享",
                "仅限今天",
                "百度网盘",
                "百度网盘会员",
                "百度网盘超级会员",
                "百度",
                "腾讯会议",
                "wps",
                "wps超级会员",
                "迅雷",
                "超级会员",
                "svip",
                "vip",
                "会员",
                "专属福利",
                "exclusive",
                "special",
                "todayonly",
            ]
            .iter()
            .any(|p| prefix.trim_end_matches([':', '｜', '|', '—', '-']) == *p)
    })
}

fn product_topic(text: &str) -> bool {
    // A typographic title may contain OCR noise. A product name alone is
    // insufficient: ocr_in_card requires two distinct corroborating offer runs.
    let length = text.chars().count();
    (3..=24).contains(&length)
        && !editorial(text)
        && mentions(
            text,
            &["超级会员", "vip会员", "svip", "专业版", "高级版", "premium"],
        )
        && !text.contains([
            '「', '」', '“', '”', '"', '?', '《', '》', '/', '\\', '.', '@',
        ])
        && !mentions(
            text,
            &[
                "已开通",
                "已订阅",
                "生效",
                "状态",
                "剩余",
                "到期",
                "我的会员",
                "会员中心",
                "会员设置",
                "已升级",
                "收据",
                "说明",
                "笔记",
                "讨论",
                "关于",
                "如何",
                "status",
                "receipt",
                "account",
                "yourpremium",
                "notes",
                "about",
                "settings",
            ],
        )
}

fn benefit_line(text: &str) -> bool {
    mentions(
        text,
        &[
            "获得更多",
            "可获",
            "更多存储空间",
            "会员特权",
            "会员权益",
            "专属权益",
            "限时享受",
            "立享",
            "立减",
            "折优惠",
            "unlockmore",
            "morestorage",
            "premiumbenefits",
            "unlockallfeatures",
            "savemore",
            "permonth",
            "unlimitedstorage",
        ],
    )
}

fn call_to_action(text: &str) -> bool {
    text.chars().count() <= 28
        && [
            "立即开通",
            "立即升级",
            "开通会员",
            "立即续费",
            "立即领取",
            "立即抢购",
            "立即试用",
            "免费试用",
            "upgradenow",
            "getpremium",
            "startfreetrial",
            "starttrial",
            "subscribenow",
            "claimoffer",
            "tryforfree",
            "getoffer",
        ]
        .iter()
        .any(|p| text.starts_with(p))
}

fn heading_line(text: &str) -> bool {
    is_heading(text) && !benefit_line(text)
}

fn exit_label(text: &str) -> Option<ExitLabel> {
    if DECLINES.contains(&text) {
        return Some(ExitLabel::Decline);
    }
    if ["关闭", "关闭弹窗", "close", "dismiss", "×", "✕", "✖", "x"].contains(&text) {
        return Some(ExitLabel::Close);
    }
    None
}

fn protected(texts: &[String], forbidden: &[String]) -> bool {
    texts.iter().any(|text| mentions(text, SENSITIVE))
        || forbidden
            .iter()
            .map(|x| folded(x))
            .filter(|s| !s.is_empty())
            .any(|kw| texts.iter().any(|s| s.contains(&kw)))
}

fn inside(outer: &RectBox, inner: &RectBox) -> bool {
    inner.width() > 0
        && inner.height() > 0
        && inner.left >= outer.left
        && inner.right <= outer.right
        && inner.top >= outer.top
        && inner.bottom <= outer.bottom
}

fn overlaps(a: &RectBox, b: &RectBox) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn area(r: &RectBox) -> i64 {
    i64::from(r.width()) * i64::from(r.height())
}

fn line_scale(a: &RectBox) -> i32 {
    a.height().clamp(10, 78)
}

fn close_to(anchor: &RectBox, target: &RectBox, window: &RectBox) -> bool {
    if !inside(window, anchor) || !inside(window, target) || overlaps(anchor, target) {
        return false;
    }
    let (ax, ay) = anchor.center();
    let (tx, ty) = target.center();
    let h = line_scale(anchor);
    // Both first-party controls are local to the prompt. The upper-right system
    // close region also covers clients which draw their own titlebar.
    (ax - tx).abs() <= (h * 23).clamp(210, 760)
        && (ay - ty).abs() <= (h * 13).clamp(150, 450)
        && !(tx > window.right - (3 * h).clamp(50, 120) && ty < window.top + (2 * h).clamp(32, 70))
        && target.width() <= (h * 15).clamp(165, 450)
        && target.height() <= (h * 4).clamp(65, 155)
}

fn compact_group(group: &RectBox, window: &RectBox) -> bool {
    inside(window, group)
        && group.width() >= 80
        && group.height() >= 42
        && area(group) * 100 < area(window) * 89
}

fn group_for<'a>(
    i: usize,
    j: usize,
    s: &'a WindowSnapshot,
    scopes: &'a [Option<RectBox>],
) -> Option<&'a RectBox> {
    let anchor = &s.nodes[i].bounds;
    let exit = &s.nodes[j].bounds;
    let a = scopes
        .get(i)
        .and_then(|r| r.as_ref())
        .filter(|r| compact_group(r, &s.bounds));
    let b = scopes
        .get(j)
        .and_then(|r| r.as_ref())
        .filter(|r| compact_group(r, &s.bounds));
    [a, b]
        .into_iter()
        .flatten()
        .filter(|g| inside(g, anchor) && inside(g, exit))
        .min_by_key(|g| area(g))
        .or_else(|| {
            (a.is_none()
                && b.is_none()
                && !s.is_likely_main_window
                && (s.has_owner || s.is_popup_style)
                && s.bounds.width() <= 1000
                && s.bounds.height() <= 700)
                .then_some(&s.bounds)
        })
}

fn heading_node(n: &UiNode) -> bool {
    !n.is_offscreen
        && n.is_enabled
        && !n.supports_window_close
        && matches!(
            n.control_type.to_ascii_lowercase().as_str(),
            "text" | "static" | "header" | "headeritem" | "group" | "custom" | "pane"
        )
}

fn action_node(n: &UiNode) -> bool {
    if n.is_offscreen || !n.is_enabled || n.supports_window_close || n.bounds.height() == 0 {
        return false;
    }
    let ty = n.control_type.to_ascii_lowercase();
    let id = folded(&n.automation_id);
    !matches!(
        id.as_str(),
        "closewindow" | "maximize" | "minimize" | "systemclosebutton"
    ) && (ty == "button"
        || ty == "hyperlink"
        || ((ty == "custom" || ty == "image") && (n.supports_invoke || n.supports_legacy_default)))
}

fn upper_right(target: &RectBox, card: &RectBox, em: i32) -> bool {
    let (x, y) = target.center();
    x >= card.right - (card.width() / 3).min((4 * em).max(50))
        && y <= card.top + (card.height() / 3).min((3 * em).max(40))
}

fn preference_match(mut results: Vec<(ExitLabel, OfferMatch)>) -> Option<OfferMatch> {
    results.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    let (rank, selected) = results.first()?;
    // Several OCR engines can expose a button twice at the same position. Multiple
    // distinct cards, or two different equally plausible exits, are ambiguous.
    if results.iter().skip(1).any(|(r, v)| {
        !overlaps(&v.target, &selected.target)
            && (!overlaps(&v.anchor, &selected.anchor) || r == rank)
    }) {
        return None;
    }
    Some(results.swap_remove(0).1)
}

pub fn protected_controls(snapshot: &WindowSnapshot, forbidden: &[String]) -> bool {
    let mut texts: Vec<_> = snapshot
        .nodes
        .iter()
        .filter(|n| !n.is_offscreen)
        .map(|n| folded(&n.name))
        .collect();
    texts.push(folded(&snapshot.window_title));
    protected(&texts, forbidden)
}

pub fn detect_controls(
    snapshot: &WindowSnapshot,
    scopes: &[Option<RectBox>],
    forbidden: &[String],
) -> Option<OfferMatch> {
    if protected_controls(snapshot, forbidden) {
        return None;
    }
    let names: Vec<_> = snapshot
        .nodes
        .iter()
        .map(|n| {
            if n.is_offscreen {
                String::new()
            } else {
                folded(&n.name)
            }
        })
        .collect();
    let mut results = Vec::new();
    for (i, h) in snapshot.nodes.iter().enumerate() {
        if !heading_node(h) || !heading_line(&names[i]) {
            continue;
        }
        for (j, t) in snapshot.nodes.iter().enumerate() {
            let Some(label) = exit_label(&names[j]) else {
                continue;
            };
            if !action_node(t) || !close_to(&h.bounds, &t.bounds, &snapshot.bounds) {
                continue;
            }
            let card = group_for(i, j, snapshot, scopes);
            let bounded_pair = scopes
                .get(i)
                .and_then(|r| r.as_ref())
                .into_iter()
                .chain(scopes.get(j).and_then(|r| r.as_ref()))
                .any(|r| compact_group(r, &snapshot.bounds));
            if bounded_pair && card.is_none() {
                continue;
            }
            // A plain Close or X can belong to the application or another dialog.
            if label == ExitLabel::Close
                && !card.is_some_and(|r| upper_right(&t.bounds, r, line_scale(&h.bounds)))
            {
                continue;
            }
            // Without a known shared container two nearby controls may actually
            // belong to a document and an unrelated notice. Require an independent
            // nearby sales action before inferring a card from flat accessibility trees.
            if card.is_none()
                && !snapshot.nodes.iter().enumerate().any(|(k, n)| {
                    k != i
                        && k != j
                        && action_node(n)
                        && call_to_action(&names[k])
                        && close_to(&h.bounds, &n.bounds, &snapshot.bounds)
                })
            {
                continue;
            }
            let local = card.unwrap_or(&snapshot.bounds);
            if names
                .iter()
                .zip(&snapshot.nodes)
                .any(|(s, n)| inside(local, &n.bounds) && mentions(s, NARRATIVE))
            {
                continue;
            }
            results.push((
                label,
                OfferMatch {
                    heading: h.name.clone(),
                    dismiss: t.name.clone(),
                    anchor: h.bounds.clone(),
                    target: t.bounds.clone(),
                    card: card.cloned(),
                    node_index: Some(j),
                },
            ));
        }
    }
    preference_match(results)
}

#[derive(Clone)]
struct Span {
    text: String,
    key: String,
    bounds: RectBox,
    confidence: f32,
}

impl GrayFrame<'_> {
    fn valid(&self) -> bool {
        self.width >= 40
            && self.height >= 40
            && self.width <= 8192
            && self.height <= 8192
            && self.bounds.width() > 0
            && self.bounds.height() > 0
            && self.width.checked_mul(self.height) == Some(self.pixels.len())
    }

    fn extents(&self) -> RectBox {
        RectBox {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        }
    }

    fn local(&self, r: &RectBox) -> RectBox {
        let x = |v: i32| {
            ((i64::from(v) - i64::from(self.bounds.left)) * self.width as i64
                / i64::from(self.bounds.width())) as i32
        };
        let y = |v: i32| {
            ((i64::from(v) - i64::from(self.bounds.top)) * self.height as i64
                / i64::from(self.bounds.height())) as i32
        };
        RectBox {
            left: x(r.left),
            top: y(r.top),
            right: x(r.right),
            bottom: y(r.bottom),
        }
    }

    fn screen(&self, r: &RectBox) -> RectBox {
        let x = |v: i32| {
            self.bounds.left
                + (i64::from(v) * i64::from(self.bounds.width()) / self.width as i64) as i32
        };
        let y = |v: i32| {
            self.bounds.top
                + (i64::from(v) * i64::from(self.bounds.height()) / self.height as i64) as i32
        };
        RectBox {
            left: x(r.left),
            top: y(r.top),
            right: x(r.right),
            bottom: y(r.bottom),
        }
    }

    fn pixel(&self, x: i32, y: i32) -> Option<u8> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        Some(self.pixels[y as usize * self.width + x as usize])
    }

    // A horizontal sweep through the margin above/below the heading finds the
    // panel fill. Two labels merely occurring nearby on a page do not supply it.
    fn edge(&self, mut x: i32, mut y: i32, dx: i32, dy: i32, bg: u8) -> (i32, i32) {
        while self
            .pixel(x + dx, y + dy)
            .is_some_and(|p| p.abs_diff(bg) <= 10)
        {
            x += dx;
            y += dy;
        }
        (x, y)
    }

    fn edge_contrast(&self, r: &RectBox, bg: u8) -> usize {
        let sides = [
            (r.left, r.top, 0, r.height(), -1, 0),
            (r.right - 1, r.top, 0, r.height(), 1, 0),
            (r.left, r.top, r.width(), 0, 0, -1),
            (r.left, r.bottom - 1, r.width(), 0, 0, 1),
        ];
        sides
            .iter()
            .filter(|&&(x, y, w, h, dx, dy)| {
                // Test several positions along each edge; a nearby letter can only
                // interrupt one scanline, and can't pass this multi-point test.
                (1..=7)
                    .filter(|k| {
                        let (x, y) = (x + w * k / 8, y + h * k / 8);
                        self.pixel(x - 2 * dx, y - 2 * dy)
                            .is_some_and(|v| v.abs_diff(bg) <= 16)
                            && [1, 2, 3, 5].iter().any(|d| {
                                self.pixel(x + dx * d, y + dy * d)
                                    .is_some_and(|v| v.abs_diff(bg) >= 12)
                            })
                    })
                    .count()
                    >= 4
            })
            .count()
    }

    fn surfaces_around(&self, text: &RectBox, button: bool) -> Vec<(RectBox, u8)> {
        let h = line_scale(text);
        let step = (h / 5).clamp(2, 7);
        let mut found = Vec::new();
        let mut checked = Vec::new();
        let frame = self.extents();
        for y in [
            text.top - 2,
            text.bottom + 1,
            text.top - step,
            text.bottom + step,
        ] {
            for x in [text.center().0, text.left - step, text.right + step] {
                let Some(bg) = self.pixel(x, y) else {
                    continue;
                };
                let left = self.edge(x, y, -1, 0, bg).0;
                let right = self.edge(x, y, 1, 0, bg).0 + 1;
                let width = right - left;
                if left > text.left - 2 || right < text.right + 2 {
                    continue;
                }
                if button && (width > text.width() + h * 10 || width < text.width() + 4) {
                    continue;
                }
                if !button && (width < (h * 5).max(78) || width > (h * 50).max(750)) {
                    continue;
                }
                for col in [left + step, right - 1 - step, text.left - step] {
                    if !self.pixel(col, y).is_some_and(|p| p.abs_diff(bg) <= 10) {
                        continue;
                    }
                    let panel = RectBox {
                        left,
                        right,
                        top: self.edge(col, y, 0, -1, bg).1,
                        bottom: self.edge(col, y, 0, 1, bg).1 + 1,
                    };
                    if !inside(&panel, text) || checked.contains(&panel) {
                        continue;
                    }
                    checked.push(panel.clone());
                    let height_ok = if button {
                        panel.height() >= text.height() + 3 && panel.height() <= (h * 4).max(36)
                    } else {
                        panel.height() >= (h * 3).max(44)
                            && panel.height() <= (h * 31).max(520)
                            && compact_group(&panel, &frame)
                            && text.center().1 <= panel.top + panel.height() * 3 / 5
                    };
                    if height_ok && self.edge_contrast(&panel, bg) >= 3 {
                        found.push((panel, bg));
                    }
                }
            }
        }
        found.sort_by_key(|(r, _)| area(r));
        found
    }
}

fn connected_cross(points: &[(i32, i32)], bounds: &RectBox) -> bool {
    let (w, h) = (bounds.width(), bounds.height());
    if i32::abs(w - h) > (w.max(h) / 4).max(2) || w.min(h) < 6 {
        return false;
    }
    let mut arms = [false; 4];
    let mut center = false;
    let mut diagonal = 0;
    for &(x, y) in points {
        let x = (x - bounds.left) as f32 / (w - 1) as f32;
        let y = (y - bounds.top) as f32 / (h - 1) as f32;
        let along_a = (x - y).abs() <= 0.20;
        let along_b = (x + y - 1.).abs() <= 0.20;
        if along_a || along_b {
            diagonal += 1;
        }
        if along_a && x < 0.22 {
            arms[0] = true;
        }
        if along_b && x > 0.78 {
            arms[1] = true;
        }
        if along_a && x > 0.78 {
            arms[2] = true;
        }
        if along_b && x < 0.22 {
            arms[3] = true;
        }
        if (x - 0.5).abs() <= 0.2 && (y - 0.5).abs() <= 0.2 {
            center = true;
        }
    }
    let n = points.len();
    center
        && arms.into_iter().all(|v| v)
        && diagonal * 100 >= n * 86
        && n * 100 < (w * h) as usize * 65
        && n >= (w + h - 3) as usize
}

fn cross_in_panel(frame: &GrayFrame<'_>, panel: &RectBox, bg: u8, em: i32) -> Option<RectBox> {
    let zone = RectBox {
        left: panel.right - (panel.width() / 3).min((4 * em).clamp(40, 108)),
        right: panel.right - 3,
        top: panel.top + 3,
        bottom: panel.top + (panel.height() / 3).min((3 * em).clamp(35, 75)),
    };
    let (w, h) = (zone.width() as usize, zone.height() as usize);
    if w < 6 || h < 6 {
        return None;
    }
    let mut ink = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            ink[y * w + x] = frame
                .pixel(zone.left + x as i32, zone.top + y as i32)
                .is_some_and(|v| v.abs_diff(bg) >= 42);
        }
    }
    let mut crosses = Vec::new();
    for i in 0..ink.len() {
        if !ink[i] {
            continue;
        }
        ink[i] = false;
        let mut stack = vec![i];
        let mut points = Vec::new();
        let mut bb = RectBox {
            left: w as i32,
            top: h as i32,
            right: 0,
            bottom: 0,
        };
        while let Some(p) = stack.pop() {
            let (x, y) = ((p % w) as i32, (p / w) as i32);
            bb.left = bb.left.min(x);
            bb.right = bb.right.max(x + 1);
            bb.top = bb.top.min(y);
            bb.bottom = bb.bottom.max(y + 1);
            points.push((x, y));
            for ny in (y - 1).max(0)..=(y + 1).min(h as i32 - 1) {
                for nx in (x - 1).max(0)..=(x + 1).min(w as i32 - 1) {
                    let n = ny as usize * w + nx as usize;
                    if ink[n] {
                        ink[n] = false;
                        stack.push(n);
                    }
                }
            }
        }
        let limit = (em * 2).clamp(18, 37);
        if bb.left <= 0
            || bb.top <= 0
            || bb.right >= w as i32
            || bb.bottom >= h as i32
            || bb.width() > limit
            || bb.height() > limit
            || !connected_cross(&points, &bb)
        {
            continue;
        }
        crosses.push(RectBox {
            left: bb.left + zone.left,
            right: bb.right + zone.left,
            top: bb.top + zone.top,
            bottom: bb.bottom + zone.top,
        });
    }
    if crosses.len() == 1 {
        crosses.pop()
    } else {
        None
    }
}

fn adjacent(a: &RectBox, b: &RectBox) -> bool {
    let h = a.height().max(b.height());
    if h < 6 || a.height().min(b.height()) * 2 < h {
        return false;
    }
    let gap_x = b.left - a.right;
    let gap_y = b.top - a.bottom;
    (gap_x >= 0 && gap_x <= h / 2 && (a.center().1 - b.center().1).abs() <= h / 3)
        || (gap_y >= 0 && gap_y <= h / 2 && (a.left - b.left).abs() <= h)
}

fn joined(a: &Span, b: &Span) -> Span {
    let r = &a.bounds;
    let s = &b.bounds;
    Span {
        text: format!("{} {}", a.text, b.text),
        key: format!("{}{}", a.key, b.key),
        confidence: a.confidence.min(b.confidence),
        bounds: RectBox {
            left: r.left.min(s.left),
            top: r.top.min(s.top),
            right: r.right.max(s.right),
            bottom: r.bottom.max(s.bottom),
        },
    }
}

fn ocr_in_card(
    frame: &GrayFrame<'_>,
    heading: &Span,
    spans: &[Span],
    card: &RectBox,
    bg: u8,
) -> Vec<(ExitLabel, OfferMatch)> {
    let local: Vec<_> = spans.iter().filter(|s| inside(card, &s.bounds)).collect();
    if local.iter().any(|s| mentions(&s.key, NARRATIVE)) {
        return Vec::new();
    }
    let context: Vec<_> = local
        .iter()
        .filter(|s| !overlaps(&s.bounds, &heading.bounds) && s.confidence >= 50.)
        .collect();
    let support = context
        .iter()
        .any(|s| mentions(&s.key, SUPPORT) || benefit_line(&s.key) || call_to_action(&s.key));
    if !heading_line(&heading.key) {
        let has_benefit = context
            .iter()
            .any(|s| s.confidence >= 60. && benefit_line(&s.key) && !call_to_action(&s.key));
        let has_cta = context
            .iter()
            .any(|s| s.confidence >= 60. && call_to_action(&s.key));
        if !has_benefit || !has_cta {
            return Vec::new();
        }
    }
    let mut hits = Vec::new();
    let ext = frame.extents();
    let result = |name: &str, r: &RectBox| OfferMatch {
        heading: display_ocr(&heading.text),
        dismiss: display_ocr(name),
        anchor: frame.screen(&heading.bounds),
        target: frame.screen(r),
        card: Some(frame.screen(card)),
        node_index: None,
    };
    for span in &local {
        let Some(label) = exit_label(&span.key) else {
            continue;
        };
        if label != ExitLabel::Decline
            || span.confidence < 60.
            || !close_to(&heading.bounds, &span.bounds, &ext)
        {
            continue;
        }
        // OCR can see captions inside images and articles. Require a shaped local
        // button, or a distinct offer CTA/benefit on the bounded panel.
        let has_plate = frame
            .surfaces_around(&span.bounds, true)
            .iter()
            .any(|(r, _)| inside(card, r) && area(r) * 2 < area(card));
        if has_plate || support {
            hits.push((label, result(&span.text, &span.bounds)));
        }
    }
    if hits.is_empty() && support {
        if let Some(cross) = cross_in_panel(frame, card, bg, line_scale(&heading.bounds)) {
            // Reject crosses attached to text (an OCR word that happens to end in x).
            let safe = local.iter().all(|s| {
                !overlaps(&s.bounds, &cross) || exit_label(&s.key) == Some(ExitLabel::Close)
            });
            if safe && close_to(&heading.bounds, &cross, &ext) {
                hits.push((ExitLabel::Close, result("×", &cross)));
            }
        }
        // A written Close button is eligible if its bounding plate is measured,
        // the label is exact, and the button belongs to this card's corner.
        for s in &local {
            if s.confidence >= 70.
                && matches!(s.key.as_str(), "关闭" | "关闭弹窗" | "close" | "dismiss")
                && upper_right(&s.bounds, card, line_scale(&heading.bounds))
                && close_to(&heading.bounds, &s.bounds, &ext)
                && frame
                    .surfaces_around(&s.bounds, true)
                    .iter()
                    .any(|(r, _)| inside(card, r) && area(r) * 2 < area(card))
            {
                hits.push((ExitLabel::Close, result(&s.text, &s.bounds)));
            }
        }
    }
    hits
}

pub fn detect_ocr(
    frame: &GrayFrame<'_>,
    lines: &[OcrLine],
    forbidden: &[String],
) -> Option<OfferMatch> {
    if !frame.valid() || lines.len() > 512 {
        return None;
    }
    let spans: Vec<_> = lines
        .iter()
        .filter(|l| {
            l.confidence.is_finite() && l.confidence >= 25. && inside(&frame.bounds, &l.bounds)
        })
        .map(|l| Span {
            text: l.text.clone(),
            key: folded(&l.text),
            bounds: frame.local(&l.bounds),
            confidence: l.confidence,
        })
        .collect();
    let mut words: Vec<_> = spans.iter().map(|s| s.key.clone()).collect();
    let mut combined_exits = Vec::new();
    let mut heads: Vec<_> = spans
        .iter()
        .filter(|s| s.confidence >= 60. && (heading_line(&s.key) || product_topic(&s.key)))
        .cloned()
        .collect();
    // Join only genuinely adjacent short fragments. Tesseract sometimes returns
    // the English and Chinese halves of a heading or a wrapped label separately.
    let fragments: Vec<_> = spans
        .iter()
        .filter(|s| !s.key.is_empty() && s.key.chars().count() <= 20)
        .collect();
    if heads.is_empty()
        && !fragments
            .iter()
            .any(|s| HEADINGS.iter().any(|p| p.starts_with(&s.key)))
    {
        return None;
    }
    for a in &fragments {
        for b in &fragments {
            if !adjacent(&a.bounds, &b.bounds) {
                continue;
            }
            let pair = joined(a, b);
            if !heading_line(&a.key)
                && !heading_line(&b.key)
                && pair.confidence >= 60.
                && heading_line(&pair.key)
            {
                heads.push(pair.clone());
            }
            if pair.confidence >= 60. && exit_label(&pair.key) == Some(ExitLabel::Decline) {
                combined_exits.push(pair.clone());
            }
            words.push(pair.key);
        }
    }
    if heads.is_empty() || heads.len() > 8 || protected(&words, forbidden) {
        return None;
    }
    let mut spans = spans;
    spans.append(&mut combined_exits);
    let mut found = Vec::new();
    for head in &heads {
        for (card, bg) in frame.surfaces_around(&head.bounds, false) {
            let mut hits = ocr_in_card(frame, head, &spans, &card, bg);
            if !hits.is_empty() {
                found.append(&mut hits);
                break;
            }
        }
    }
    preference_match(found)
}

// ---- Stand-alone promotional popup windows -------------------------------
// A small secondary window is judged as a whole. It does not need to be the
// foreground window, and the whole window is closed, so no button position is
// required. The Windows runner decides which windows are popup candidates.

#[derive(Clone, Debug, PartialEq)]
pub struct PopupOffer {
    pub heading: String,
    /// A control in the popup which declines or closes it, when one is exposed.
    pub exit: Option<usize>,
}

// Purchase, sign-in, update and meeting-join dialogs are never promotions.
const POPUP_GUARD: &[&str] = &[
    "微信支付",
    "支付宝",
    "扫码支付",
    "支付方式",
    "应付",
    "实付",
    "订单",
    "服务协议",
    "登录",
    "注册账号",
    "账号安全",
    "密码",
    "新版本",
    "版本更新",
    "更新日志",
    "安装包",
    "安装更新",
    "下载完成",
    "正在下载",
    "加入会议",
    "会议号",
    "入会",
    "signin",
    "login",
    "password",
    "paymentmethod",
    "checkout",
    "newversion",
    "updateavailable",
    "releasenotes",
];

const POPUP_PROMO: &[&str] = &[
    "限时活动",
    "专属优惠",
    "优惠券",
    "新人礼",
    "新人专享",
    "大促",
    "秒杀",
    "特惠",
    "立减",
    "抽奖",
    "免费领",
    "0元",
    "限时抢",
    "福利",
    "红包",
    "满减",
    "折起",
    "低至",
    "了解详情",
    "查看详情",
    "limitedtime",
    "flashsale",
    "coupon",
    "%off",
];

pub fn popup_shape(s: &WindowSnapshot) -> bool {
    !s.is_likely_main_window
        && (180..=1100).contains(&s.bounds.width())
        && (90..=820).contains(&s.bounds.height())
}

fn popup_heading(text: &str) -> bool {
    if heading_line(text) {
        return true;
    }
    (4..=32).contains(&text.chars().count())
        && !editorial(text)
        && !text.contains(['?', '/', '\\', '@'])
        && mentions(
            text,
            &[
                "升级", "开通", "续费", "订阅", "解锁", "领取", "抢购", "试用", "upgrade",
                "subscribe", "unlock", "renew",
            ],
        )
        && mentions(
            text,
            &[
                "会员", "vip", "专业版", "商业版", "企业版", "高级版", "旗舰版", "尊享版", "特权",
                "权益", "优惠", "礼包", "福利", "红包", "premium", "proplan", "discount",
            ],
        )
        && !mentions(
            text,
            &[
                "已开通", "已升级", "已续费", "已订阅", "已领取", "成功", "失败", "到账", "记录",
                "管理", "设置", "状态", "说明",
            ],
        )
}

fn promo_line(text: &str) -> bool {
    mentions(text, SUPPORT)
        || mentions(text, POPUP_PROMO)
        || benefit_line(text)
        || call_to_action(text)
}

fn ad_badge(text: &str) -> bool {
    matches!(text, "广告" | "推广" | "advertisement" | "sponsored")
}

fn offer_text(text: &str) -> bool {
    popup_heading(text)
        || promo_line(text)
        || ad_badge(text)
        || exit_label(text) == Some(ExitLabel::Decline)
}

/// `parts` names the source fragments of a text, so that a heading joined from
/// two OCR fragments cannot be corroborated by one of its own halves.
struct PopupText {
    key: String,
    parts: (usize, usize),
}

fn popup_evidence(texts: &[PopupText]) -> Option<usize> {
    let apart = |a: &PopupText, b: &PopupText| {
        a.key != b.key
            && a.parts.0 != b.parts.0
            && a.parts.0 != b.parts.1
            && a.parts.1 != b.parts.0
            && a.parts.1 != b.parts.1
    };
    let live: Vec<_> = (0..texts.len())
        .filter(|&i| texts[i].key.chars().count() >= 2)
        .collect();
    // An offer headline together with an independent sales or decline label.
    for &i in &live {
        if popup_heading(&texts[i].key)
            && live.iter().any(|&k| {
                apart(&texts[i], &texts[k])
                    && (promo_line(&texts[k].key)
                        || exit_label(&texts[k].key) == Some(ExitLabel::Decline))
            })
        {
            return Some(i);
        }
    }
    // The advertising label which commercial popups are required to carry.
    if let Some(&i) = live.iter().find(|&&i| ad_badge(&texts[i].key)) {
        return Some(i);
    }
    // Without a headline: several sales lines, a purchase button and a way to decline.
    let mut promo: Vec<usize> = Vec::new();
    for &i in &live {
        if promo_line(&texts[i].key) && promo.iter().all(|&k| apart(&texts[i], &texts[k])) {
            promo.push(i);
        }
    }
    let cta = live.iter().any(|&i| call_to_action(&texts[i].key));
    let exit = live
        .iter()
        .any(|&i| exit_label(&texts[i].key) == Some(ExitLabel::Decline));
    (promo.len() >= 2 && cta && exit).then(|| promo[0])
}

fn popup_guarded(keys: &[String], forbidden: &[String]) -> bool {
    protected(keys, forbidden)
        || keys
            .iter()
            .any(|k| mentions(k, POPUP_GUARD) || mentions(k, NARRATIVE))
}

pub fn detect_popup_controls(s: &WindowSnapshot, forbidden: &[String]) -> Option<PopupOffer> {
    let visible: Vec<usize> = (0..s.nodes.len())
        .filter(|&i| !s.nodes[i].is_offscreen)
        .collect();
    // Working surfaces have inputs, lists of data or menus. An offer card has none.
    if visible.iter().any(|&i| {
        matches!(
            s.nodes[i].control_type.to_ascii_lowercase().as_str(),
            "edit"
                | "password"
                | "tree"
                | "treeitem"
                | "datagrid"
                | "dataitem"
                | "menubar"
                | "menuitem"
                | "tab"
                | "tabitem"
                | "combobox"
                | "slider"
                | "calendar"
        )
    }) || visible.iter().filter(|&&i| action_node(&s.nodes[i])).count() > 8
    {
        return None;
    }
    let mut texts: Vec<PopupText> = visible
        .iter()
        .map(|&i| PopupText {
            key: folded(&s.nodes[i].name),
            parts: (i, i),
        })
        .collect();
    let title = s.nodes.len();
    texts.push(PopupText {
        key: folded(&s.window_title),
        parts: (title, title),
    });
    let keys: Vec<String> = texts.iter().map(|t| t.key.clone()).collect();
    let length: usize = keys.iter().map(|k| k.chars().count()).sum();
    if keys.iter().filter(|k| !k.is_empty()).count() > 48
        || length > 800
        || popup_guarded(&keys, forbidden)
    {
        return None;
    }
    let found = texts[popup_evidence(&texts)?].parts.0;
    let heading = if found == title {
        s.window_title.clone()
    } else {
        s.nodes[found].name.clone()
    };
    let exits = |wanted: ExitLabel| {
        visible.iter().copied().find(|&i| {
            let n = &s.nodes[i];
            action_node(n)
                && exit_label(&folded(&n.name)) == Some(wanted)
                && (wanted == ExitLabel::Decline || upper_right(&n.bounds, &s.bounds, 16))
        })
    };
    Some(PopupOffer {
        heading: heading.trim().to_owned(),
        exit: exits(ExitLabel::Decline).or_else(|| exits(ExitLabel::Close)),
    })
}

/// Text read from the picture of a popup whose controls are not exposed.
pub fn detect_popup_ocr(lines: &[OcrLine], forbidden: &[String]) -> Option<String> {
    let spans: Vec<Span> = lines
        .iter()
        .filter(|l| l.confidence.is_finite() && l.confidence >= 50.)
        .map(|l| Span {
            text: l.text.clone(),
            key: folded(&l.text),
            bounds: l.bounds.clone(),
            confidence: l.confidence,
        })
        .filter(|s| !s.key.is_empty())
        .collect();
    if spans.is_empty() || spans.len() > 60 {
        return None;
    }
    let mut texts: Vec<PopupText> = Vec::new();
    let mut shown: Vec<String> = Vec::new();
    for (i, s) in spans.iter().enumerate() {
        texts.push(PopupText {
            key: s.key.clone(),
            parts: (i, i),
        });
        shown.push(display_ocr(&s.text));
    }
    for (i, a) in spans.iter().enumerate() {
        for (j, b) in spans.iter().enumerate() {
            if i == j
                || a.key.chars().count() > 20
                || b.key.chars().count() > 20
                || !adjacent(&a.bounds, &b.bounds)
            {
                continue;
            }
            let pair = joined(a, b);
            if pair.confidence >= 60. {
                shown.push(display_ocr(&pair.text));
                texts.push(PopupText {
                    key: pair.key,
                    parts: (i, j),
                });
            }
        }
    }
    let keys: Vec<String> = texts.iter().map(|t| t.key.clone()).collect();
    if popup_guarded(&keys, forbidden) {
        return None;
    }
    // A picture has no control structure to tell a card from an application
    // screen which merely contains a banner, so the offer has to dominate it.
    let lines: Vec<&Span> = spans.iter().filter(|s| s.key.chars().count() >= 2).collect();
    let selling = lines.iter().filter(|s| offer_text(&s.key)).count();
    if lines.len() > 16 || selling * 3 < lines.len() {
        return None;
    }
    popup_evidence(&texts).map(|i| shown[i].clone())
}


#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> RectBox {
        RectBox {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }
    fn node(role: &str, text: &str, r: RectBox) -> UiNode {
        UiNode {
            node_id: String::new(),
            control_type: role.into(),
            name: text.into(),
            automation_id: String::new(),
            bounds: r,
            class_name: role.into(),
            supports_invoke: role == "Button",
            supports_window_close: false,
            supports_legacy_default: false,
            is_enabled: true,
            is_offscreen: false,
        }
    }
    fn fixture() -> WindowSnapshot {
        WindowSnapshot {
            hwnd: 1,
            pid: 99,
            process_name: "NeverRegistered.exe".into(),
            window_class: "DesktopApp".into(),
            window_title: "Cloud files".into(),
            bounds: rect(0, 0, 720, 500),
            is_popup_style: false,
            is_tool_window: false,
            has_owner: false,
            is_likely_main_window: true,
            nodes: vec![
                node("Text", "开通超级会员", rect(205, 155, 151, 27)),
                node("Button", "暂时不用", rect(205, 277, 92, 29)),
                node("Button", "立即开通", rect(386, 277, 100, 29)),
            ],
        }
    }

    #[test]
    fn unknown_app_control_rule_finds_first_offer_with_explicit_decline() {
        let s = fixture();
        let a = detect_controls(&s, &[], &[]).unwrap();
        assert_eq!(a.node_index, Some(1));
        assert_eq!(a.target, s.nodes[1].bounds);
        assert_eq!(a.anchor, s.nodes[0].bounds);
        let mut en = s.clone();
        en.nodes[0].name = "Upgrade to Premium".into();
        en.nodes[1].name = "No, thanks".into();
        assert!(detect_controls(&en, &[], &[]).is_some());
    }

    #[test]
    fn only_local_named_close_in_its_bounded_group_is_eligible() {
        let mut s = fixture();
        let card = rect(175, 120, 356, 225);
        s.nodes[1] = node("Button", "×", rect(487, 133, 24, 21));
        assert!(detect_controls(&s, &[], &[]).is_none());
        assert!(
            detect_controls(&s, &[Some(card.clone()), Some(card.clone()), None], &[]).is_some()
        );
        s.nodes[1].bounds = rect(680, 4, 30, 23);
        assert!(detect_controls(&s, &[Some(card.clone()), None, None], &[]).is_none());
        s.nodes[1] = node("Button", "暂时不用", rect(546, 155, 88, 31));
        assert!(
            detect_controls(&s, &[Some(card), Some(rect(535, 120, 160, 160)), None], &[]).is_none()
        );
    }

    #[test]
    fn genuine_dismiss_has_to_be_enabled_visible_and_separate_from_text() {
        let mut s = fixture();
        for action in [
            "购买",
            "我知道了",
            "确定",
            "立即开通",
            "取消",
            "关闭窗口",
            "以后再说（会立即付费）",
        ] {
            s.nodes[1].name = action.into();
            assert!(detect_controls(&s, &[], &[]).is_none(), "{action}");
        }
        s.nodes[1].name = "Not now".into();
        s.nodes[1].control_type = "Text".into();
        assert!(detect_controls(&s, &[], &[]).is_none());
        s.nodes[1].control_type = "Button".into();
        s.nodes[1].is_enabled = false;
        assert!(detect_controls(&s, &[], &[]).is_none());
        s.nodes[1].is_enabled = true;
        s.nodes[1].is_offscreen = true;
        assert!(detect_controls(&s, &[], &[]).is_none());
    }

    #[test]
    fn receipts_documents_regular_notifications_and_protected_confirmations_stay_open() {
        for title in [
            "会员中心",
            "同步完成",
            "会员设置",
            "开通超级会员.pdf",
            "“开通超级会员” 是什么意思",
            "如何开通会员",
            "Can an app say Upgrade to Premium in a note?",
            "Your Premium subscription receipt",
            "Upgrade to Premium invoice",
            "开通会员收据",
            "VIP",
        ] {
            let mut s = fixture();
            s.nodes[0].name = title.into();
            assert!(detect_controls(&s, &[], &[]).is_none(), "{title}");
        }
        for danger in ["确认付款", "Unsaved changes", "聊天记录", "操作教程"] {
            let mut s = fixture();
            s.nodes.push(node("Text", danger, rect(205, 212, 110, 22)));
            assert!(detect_controls(&s, &[], &[]).is_none(), "{danger}");
        }
        let mut s = fixture();
        s.nodes
            .push(node("Text", "家庭保险", rect(205, 212, 110, 22)));
        assert!(detect_controls(&s, &[], &["家庭保险".into()]).is_none());
        s.nodes.pop();
        s.nodes
            .push(node("Button", "以后再说", rect(318, 277, 71, 25)));
        assert!(detect_controls(&s, &[], &[]).is_none());
    }

    const W: usize = 640;
    const H: usize = 450;
    fn fill(image: &mut [u8], bounds: &RectBox, gray: u8) {
        for y in bounds.top..bounds.bottom {
            for x in bounds.left..bounds.right {
                image[y as usize * W + x as usize] = gray;
            }
        }
    }
    fn text(s: &str, x: i32, y: i32, w: i32, h: i32) -> OcrLine {
        OcrLine {
            text: s.to_string(),
            bounds: rect(x, y, w, h),
            confidence: 91.,
        }
    }
    struct Drawing {
        pixels: Vec<u8>,
        lines: Vec<OcrLine>,
        body: u8,
        ink: u8,
    }
    impl Drawing {
        fn new(light: bool, plate: bool) -> Self {
            let (page, body, ink) = if light { (185, 246, 41) } else { (27, 61, 226) };
            let mut m = Self {
                pixels: vec![page; W * H],
                body,
                ink,
                lines: vec![
                    text("开 通 超 级 会 员", 184, 145, 143, 23),
                    text("升级会员可获得更多存储空间", 184, 200, 187, 14),
                    text("暂 时 不 用", 196, 265, 62, 17),
                ],
            };
            fill(&mut m.pixels, &rect(153, 111, 340, 211), body);
            fill(&mut m.pixels, &rect(153, 111, 340, 3), 132);
            if plate {
                fill(
                    &mut m.pixels,
                    &rect(177, 255, 105, 36),
                    if light { 211 } else { 93 },
                );
            }
            for line in &m.lines {
                for x in (line.bounds.left..line.bounds.right).step_by(5) {
                    fill(
                        &mut m.pixels,
                        &rect(x, line.bounds.top, 2, line.bounds.height()),
                        ink,
                    );
                }
            }
            m
        }
        fn frame(&self) -> GrayFrame<'_> {
            GrayFrame {
                pixels: &self.pixels,
                width: W,
                height: H,
                bounds: rect(0, 0, W as i32, H as i32),
            }
        }
        fn cross(&mut self, x: i32, y: i32) {
            for i in 0..13 {
                fill(&mut self.pixels, &rect(x + i, y + i, 1, 2), self.ink);
                fill(&mut self.pixels, &rect(x + 12 - i, y + i, 1, 2), self.ink);
            }
        }
        fn add_x_only(&mut self) {
            self.lines
                .retain(|l| exit_label(&folded(&l.text)).is_none());
            self.cross(462, 129);
        }
    }

    #[test]
    fn drawn_explicit_decline_first_encounter_dark_light_and_english() {
        for light in [false, true] {
            let mut d = Drawing::new(light, true);
            let decline = &d.lines[2].bounds;
            let offer = detect_ocr(&d.frame(), &d.lines, &[]).unwrap();
            assert_eq!(&offer.target, decline);
            assert_eq!(offer.node_index, None);
            d.lines[0].text = "Upgrade to Premium".into();
            d.lines[1].text = "Unlock more storage".into();
            d.lines[2].text = "No, thanks".into();
            assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_some());
        }
    }

    #[test]
    fn ocr_preserves_coordinates_on_a_scaled_negative_origin_monitor() {
        let mut d = Drawing::new(false, true);
        let mut frame = d.frame();
        frame.bounds = rect(-1280, 125, (W * 2) as i32, (H * 2) as i32);
        let scaled = d
            .lines
            .iter()
            .map(|l| OcrLine {
                text: l.text.clone(),
                bounds: frame.screen(&l.bounds),
                confidence: l.confidence,
            })
            .collect::<Vec<_>>();
        let m = detect_ocr(&frame, &scaled, &[]).unwrap();
        assert_eq!(m.target, scaled[2].bounds);
        d.lines[2].confidence = 55.;
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
    }

    #[test]
    fn verified_x_shape_is_required_and_ambiguous_icons_are_left_alone() {
        let mut d = Drawing::new(false, false);
        d.add_x_only();
        let m = detect_ocr(&d.frame(), &d.lines, &[]).unwrap();
        assert_eq!(m.dismiss, "×");
        assert_eq!(m.target.center(), (468, 136));
        d.cross(438, 128);
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
        let mut plus = Drawing::new(true, false);
        plus.lines.pop();
        fill(&mut plus.pixels, &rect(468, 129, 2, 14), plus.ink);
        fill(&mut plus.pixels, &rect(462, 135, 14, 2), plus.ink);
        assert!(detect_ocr(&plus.frame(), &plus.lines, &[]).is_none());
    }

    #[test]
    fn header_and_button_in_different_cards_or_underlying_document_do_not_pair() {
        let mut d = Drawing::new(false, true);
        d.lines[2].bounds = rect(507, 210, 70, 18);
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
        d = Drawing::new(false, true);
        fill(&mut d.pixels, &rect(0, 0, W as i32, H as i32), d.body);
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
        d = Drawing::new(false, true);
        d.lines.push(text("使用 教 程", 188, 230, 86, 15));
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
    }

    #[test]
    fn normal_and_payment_cards_with_the_exact_same_button_stay_visible() {
        let mut d = Drawing::new(false, true);
        d.lines[0].text = "同步已完成".into();
        d.lines[1].text = "文件已同步".into();
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
        d = Drawing::new(false, true);
        d.lines[1].text = "确认 付款".into();
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
        d.lines[1].text = "私人文档".into();
        assert!(detect_ocr(&d.frame(), &d.lines, &["私人文档".into()]).is_none());
        d = Drawing::new(true, false);
        d.add_x_only();
        d.lines.remove(1);
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
    }

    #[test]
    fn adjacent_ocr_fragments_can_complete_a_label_and_also_a_protected_phrase() {
        let mut d = Drawing::new(false, true);
        d.lines[2] = text("No", 196, 265, 21, 17);
        d.lines.push(text("thanks", 219, 265, 44, 17));
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_some());
        d.lines.push(text("确认", 184, 232, 33, 15));
        d.lines.push(text("付款", 220, 232, 33, 15));
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
    }
    #[test]
    fn noisy_product_title_requires_benefits_and_a_separate_sales_cta() {
        let mut d = Drawing::new(false, true);
        d.lines[0].text = "升绒超級专业版".into();
        d.lines.push(text("立即开通", 350, 263, 77, 17));
        let h = detect_ocr(&d.frame(), &d.lines, &[]).unwrap();
        assert_eq!(h.anchor, d.lines[0].bounds);
        d.lines[0].text = "会员设置：超级会员".into();
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
        d.lines[0].text = "体验 SVIP".into();
        d.lines.pop();
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
        d.lines.push(text("立即开通", 350, 263, 77, 17));
        d.lines[1].text = "账户状态".into();
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
    }
    #[test]
    fn article_text_and_unscoped_unrelated_exit_need_more_evidence() {
        let mut s = fixture();
        s.nodes.pop(); // heading and a nearby "Not now" but no known common group or sales action
        assert!(detect_controls(&s, &[], &[]).is_none());
        s.nodes[0].name = "Upgrade to premium tutorial".into();
        let g = Some(rect(175, 120, 360, 210));
        assert!(detect_controls(&s, &[g.clone(), g], &[]).is_none());
        let mut d = Drawing::new(false, true);
        d.lines[0].text = "开通超级会员的步骤".into();
        d.lines.push(text("立即开通", 350, 263, 77, 17));
        assert!(detect_ocr(&d.frame(), &d.lines, &[]).is_none());
    }
    #[test]
    fn ocr_logs_restore_natural_chinese_spacing_and_keep_english_words_separate() {
        assert_eq!(display_ocr(" 开通 超级　会 员 "), "开通超级会员");
        assert_eq!(display_ocr("暂时 不 用"), "暂时不用");
        assert_eq!(display_ocr("Upgrade to Premium"), "Upgrade to Premium");
        assert_eq!(display_ocr("No, thanks"), "No, thanks");
        assert_eq!(display_ocr("开 通 VIP 会员"), "开通 VIP 会员");
        let d = Drawing::new(false, true);
        let m = detect_ocr(&d.frame(), &d.lines, &[]).unwrap();
        assert_eq!(
            (m.heading.as_str(), m.dismiss.as_str()),
            ("开通超级会员", "暂时不用")
        );
        assert_eq!(m.target, d.lines[2].bounds);
    }

    fn popup(nodes: Vec<UiNode>) -> WindowSnapshot {
        WindowSnapshot {
            hwnd: 7,
            pid: 99,
            process_name: "wemeetapp.exe".into(),
            window_class: "TXGuiFoundation".into(),
            window_title: "腾讯会议".into(),
            bounds: rect(600, 300, 520, 360),
            is_popup_style: true,
            is_tool_window: false,
            has_owner: true,
            is_likely_main_window: false,
            nodes,
        }
    }
    fn line(text: &str, r: RectBox) -> OcrLine {
        OcrLine {
            text: text.into(),
            bounds: r,
            confidence: 88.,
        }
    }

    #[test]
    fn promotional_popup_is_recognised_without_being_foreground_or_listed() {
        let s = popup(vec![
            node("Text", "升级至腾讯会议商业版", rect(640, 340, 300, 30)),
            node("Text", "不限时长会议，支持云录制", rect(640, 390, 300, 22)),
            node("Button", "立即升级", rect(760, 580, 120, 36)),
            node("Button", "关闭", rect(1080, 310, 24, 24)),
        ]);
        assert!(popup_shape(&s));
        let offer = detect_popup_controls(&s, &[]).unwrap();
        assert_eq!(offer.heading, "升级至腾讯会议商业版");
        assert_eq!(offer.exit, Some(3));
        let mut decline = s.clone();
        decline.nodes.push(node("Button", "暂不升级", rect(640, 580, 100, 36)));
        assert_eq!(detect_popup_controls(&decline, &[]).unwrap().exit, Some(4));
        // The window is closed as a whole when it exposes no exit control.
        let mut bare = s.clone();
        bare.nodes.truncate(3);
        assert_eq!(detect_popup_controls(&bare, &[]).unwrap().exit, None);
        let badge = popup(vec![
            node("Text", "今日热点", rect(640, 340, 200, 30)),
            node("Text", "广告", rect(1060, 630, 40, 18)),
        ]);
        assert!(detect_popup_controls(&badge, &[]).is_some());
    }

    #[test]
    fn ordinary_small_windows_are_never_treated_as_promotions() {
        for texts in [
            vec!["发现新版本", "立即升级", "暂不升级"],
            vec!["开通超级会员", "立即开通", "微信支付", "应付 ¥25"],
            vec!["开通会员", "立即开通", "开通即同意《会员服务协议》"],
            vec!["您已升级为专业版会员", "立即体验"],
            vec!["加入会议", "会议号", "升级商业版", "立即升级"],
            vec!["登录后领取会员福利", "立即领取"],
            vec!["是否保存对文档的更改", "保存", "不保存"],
            vec!["会议即将开始", "立即体验"],
            vec!["张三邀请你加入群聊", "同意", "忽略"],
            vec!["确认付款", "开通超级会员", "立即开通"],
        ] {
            let nodes = texts
                .iter()
                .enumerate()
                .map(|(i, t)| node("Text", t, rect(640, 340 + 40 * i as i32, 300, 30)))
                .collect();
            assert!(detect_popup_controls(&popup(nodes), &[]).is_none(), "{texts:?}");
        }
        let mut form = popup(vec![
            node("Text", "开通超级会员", rect(640, 340, 300, 30)),
            node("Button", "立即开通", rect(760, 580, 120, 36)),
        ]);
        assert!(detect_popup_controls(&form, &["超级会员".into()]).is_none());
        form.nodes.push(node("Edit", "", rect(640, 400, 300, 30)));
        assert!(detect_popup_controls(&form, &[]).is_none());
        let mut main = popup(Vec::new());
        main.is_likely_main_window = true;
        assert!(!popup_shape(&main));
        main.is_likely_main_window = false;
        main.bounds = rect(0, 0, 1400, 900);
        assert!(!popup_shape(&main));
    }

    #[test]
    fn painted_popup_needs_the_offer_to_dominate_the_picture() {
        let card = [
            line("升级 专业 版", rect(40, 30, 180, 30)),
            line("解锁 更 多 会议 时长", rect(40, 80, 240, 22)),
            line("立即 升级", rect(300, 280, 110, 32)),
            line("暂不 需要", rect(60, 280, 110, 32)),
        ];
        assert_eq!(detect_popup_ocr(&card, &[]).as_deref(), Some("升级专业版"));
        // Fragments of one headline cannot vouch for each other.
        let split = [
            line("立即 开通", rect(40, 30, 96, 30)),
            line("会员", rect(140, 30, 48, 30)),
        ];
        assert!(detect_popup_ocr(&split, &[]).is_none());
        let mut home: Vec<OcrLine> = [
            "快速会议", "预定会议", "共享屏幕", "历史会议", "今天", "暂无会议", "设置", "个人资料",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| line(t, rect(30, 20 + 44 * i as i32, 160, 26)))
        .collect();
        home.push(line("升级专业版", rect(30, 420, 150, 26)));
        home.push(line("立即升级", rect(30, 470, 120, 26)));
        assert!(detect_popup_ocr(&home, &[]).is_none());
        let pay = [
            line("开通超级会员", rect(40, 30, 180, 30)),
            line("立即开通", rect(300, 280, 110, 32)),
            line("支付宝", rect(60, 200, 80, 24)),
        ];
        assert!(detect_popup_ocr(&pay, &[]).is_none());
        let mut faint = card.to_vec();
        for l in &mut faint {
            l.confidence = 31.;
        }
        assert!(detect_popup_ocr(&faint, &[]).is_none());
    }
}
