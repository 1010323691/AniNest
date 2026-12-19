//! mpv 接管时的弹幕：把整集弹幕排成 ASS 字幕，作为副字幕叠在画面上（ADR 0011）。
//!
//! 排布与网页弹幕层（`src/features/danmaku/danmaku-layout.ts`）用同一套参数：8 秒横穿、顶部底部停留 4 秒、
//! 行高为字号 1.25 倍、显示区域为上方 3/4，放不下就丢掉。mpv 拿不到网页播放器的本机设置，按默认值排。

use std::fmt::Write as _;

use super::Comment;

const WIDTH: f64 = 1920.0;
const HEIGHT: f64 = 1080.0;
/// 与网页弹幕层「中」号在 1080p 下相同（受上限 36 约束）
const FONT_SIZE: f64 = 36.0;
const SCROLL_SECONDS: f64 = 8.0;
const FIXED_SECONDS: f64 = 4.0;
const LINE_HEIGHT: f64 = 1.25;
const GAP: f64 = 1.0;
const AREA: f64 = 0.75;
/// mpv 里给弹幕字幕起的名字，据此找到它并设为副字幕
pub const TRACK_TITLE: &str = "AniNest 弹幕";

/// 估计文字宽度：全角字一个字号宽，半角字约半个
fn text_width(text: &str) -> f64 {
    text.chars().map(|c| if c.is_ascii() { 0.55 } else { 1.0 }).sum::<f64>() * FONT_SIZE
}

fn speed(width: f64) -> f64 {
    (WIDTH + width) / SCROLL_SECONDS
}

fn timestamp(t: f64) -> String {
    let cs = (t.max(0.0) * 100.0).round() as u64;
    format!("{}:{:02}:{:02}.{:02}", cs / 360_000, cs / 6000 % 60, cs / 100 % 60, cs % 100)
}

/// ASS 的颜色是 &HBBGGRR
fn color(rgb: u32) -> String {
    format!("&H{:02X}{:02X}{:02X}&", rgb & 0xFF, (rgb >> 8) & 0xFF, (rgb >> 16) & 0xFF)
}

/// 弹幕文字里不能有覆盖标签与换行
fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '{' => '｛',
            '}' => '｝',
            '\\' => '＼',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

pub fn render(comments: &[Comment]) -> String {
    let rows = ((HEIGHT * AREA) / (FONT_SIZE * LINE_HEIGHT)).floor().max(1.0) as usize;
    let line = FONT_SIZE * LINE_HEIGHT;
    let area_bottom = rows as f64 * line;
    let pad = (line - FONT_SIZE) / 2.0;
    let mut sorted: Vec<&Comment> = comments.iter().filter(|c| c.time.is_finite() && c.time >= 0.0 && !c.text.is_empty()).collect();
    sorted.sort_by(|a, b| a.time.total_cmp(&b.time).then_with(|| a.text.cmp(&b.text)));
    let mut scroll: Vec<Option<(f64, f64, f64)>> = vec![None; rows];
    let mut top = vec![f64::NEG_INFINITY; rows];
    let mut bottom = vec![f64::NEG_INFINITY; rows];
    let mut out = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {WIDTH}\nPlayResY: {HEIGHT}\nWrapStyle: 2\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Danmaku,sans-serif,{FONT_SIZE},&H26FFFFFF,&H26FFFFFF,&H40000000,&H00000000,1,0,0,0,100,100,0,0,1,1.6,0,7,0,0,0,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    for c in sorted {
        let width = text_width(&c.text);
        let text = escape(&c.text);
        let (start, end, tags) = if c.mode == 4 || c.mode == 5 {
            let lanes = if c.mode == 5 { &mut top } else { &mut bottom };
            let Some(row) = lanes.iter().position(|end| *end <= c.time) else { continue };
            lanes[row] = c.time + FIXED_SECONDS;
            let y = if c.mode == 5 {
                row as f64 * line
            } else {
                area_bottom - (row + 1) as f64 * line
            } + pad;
            (c.time, c.time + FIXED_SECONDS, format!("\\an8\\pos({},{y:.0})", WIDTH / 2.0))
        } else {
            let v = speed(width);
            let gap = FONT_SIZE * GAP;
            let Some(row) = scroll.iter().position(|prev| match prev {
                None => true,
                Some((start, w, pv)) => {
                    let dt = c.time - start;
                    let remaining = start + SCROLL_SECONDS - c.time;
                    pv * dt >= w + gap && (remaining <= 0.0 || v * remaining <= WIDTH)
                }
            }) else {
                continue;
            };
            scroll[row] = Some((c.time, width, v));
            let y = row as f64 * line + pad;
            (c.time, c.time + SCROLL_SECONDS, format!("\\move({WIDTH},{y:.0},{:.0},{y:.0})", -width))
        };
        // 平台用户弹幕加下划线作为标识（与网页弹幕层一致）
        let mark = if c.source == crate::danmaku::Source::Aninest { "\\u1" } else { "" };
        let _ = writeln!(
            out,
            "Dialogue: 0,{},{},Danmaku,,0,0,0,,{{{tags}{mark}\\c{}}}{text}",
            timestamp(start),
            timestamp(end),
            color(c.color)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(time: f64, mode: u8, text: &str) -> Comment {
        Comment {
            time,
            mode,
            color: 0xFF8000,
            text: text.into(),
            source: crate::danmaku::Source::Dandan,
        }
    }

    #[test]
    fn underlines_platform_comments() {
        let mut platform = c(1.0, 1, "平台");
        platform.source = crate::danmaku::Source::Aninest;
        let ass = render(&[c(1.0, 1, "弹弹"), platform]);
        let events: Vec<&str> = ass.lines().filter(|l| l.starts_with("Dialogue:")).collect();
        let line = |text: &str| events.iter().find(|l| l.ends_with(text)).copied().unwrap_or_default();
        assert!(!line("弹弹").contains("\\u1"), "{}", line("弹弹"));
        assert!(line("平台").contains("\\u1\\c&H"), "{}", line("平台"));
    }

    #[test]
    fn renders_scroll_top_and_bottom_events() {
        let ass = render(&[c(65.5, 1, "前方{高能}\\N"), c(3.0, 5, "顶"), c(3.0, 4, "底")]);
        assert!(ass.contains("PlayResY: 1080"));
        let events: Vec<&str> = ass.lines().filter(|l| l.starts_with("Dialogue:")).collect();
        assert_eq!(events.len(), 3);
        assert!(events[0].contains("0:00:03.00,0:00:07.00") && events.iter().any(|e| e.contains("\\an8\\pos(960,")));
        let scroll = events.iter().find(|e| e.contains("\\move(")).unwrap();
        assert!(scroll.starts_with("Dialogue: 0,0:01:05.50,0:01:13.50,"));
        assert!(scroll.contains("\\c&H0080FF&"), "颜色按 BGR 写");
        assert!(scroll.ends_with("前方｛高能｝＼N"), "文字里的覆盖标签被转义: {scroll}");
        // 底部弹幕贴着显示区域（上方 3/4）底边：第 0 行的顶边 = 18 行 × 45 − 45 + 4.5
        assert!(events.iter().any(|e| e.contains("\\pos(960,770)")));
    }

    #[test]
    fn crowded_tracks_drop_instead_of_overlapping() {
        let many: Vec<Comment> = (0..200).map(|i| c(1.0, 1, &format!("弹幕{i}"))).collect();
        let ass = render(&many);
        let n = ass.lines().filter(|l| l.starts_with("Dialogue:")).count();
        assert_eq!(n, 18, "同一时刻每条轨道只放一条");
    }
}
