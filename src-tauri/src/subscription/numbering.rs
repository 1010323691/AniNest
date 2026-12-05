//! 标题中的整段编号只采用一种解释。

use super::matching::season_number;
use crate::providers::release_parser::ParsedRelease;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EpisodeRange {
    pub first: i64,
    pub last: i64,
}

impl ParsedRelease {
    pub fn numbered_range(&self) -> Option<EpisodeRange> {
        let (first, last) = self.batch_range.or_else(|| self.episode.map(|e| (e, e)))?;
        Some(EpisodeRange {
            first: first.into(),
            last: last.into(),
        })
    }
}

#[derive(Default, Clone, Copy)]
pub struct Numbering {
    pub offset: Option<i64>,
    pub total: Option<i64>,
    pub season: Option<u32>,
}

impl Numbering {
    pub fn for_subject(offset: Option<i64>, total: Option<i64>, known_first: bool, names: &[&str]) -> Self {
        let season = names.iter().find_map(|name| season_number(name)).or_else(|| known_first.then_some(1));
        Self { offset, total, season }
    }

    pub fn interpretations(self, parsed: &ParsedRelease) -> [Option<EpisodeRange>; 2] {
        let Some(raw) = parsed.numbered_range() else { return [None, None] };
        let named_season = parsed.title.as_deref().and_then(season_number);
        if named_season.is_some_and(|named| self.season.or(parsed.season).is_some_and(|season| season != named)) {
            return [None, None];
        }
        let fits = |range: EpisodeRange| range.first > 0 && range.last >= range.first && self.total.filter(|t| *t > 0).is_none_or(|t| range.last <= t);
        let shift = || {
            self.offset.filter(|o| *o > 0).and_then(|offset| {
                let shifted = EpisodeRange {
                    first: raw.first - offset,
                    last: raw.last - offset,
                };
                fits(shifted).then_some(shifted)
            })
        };
        if let Some(season) = parsed.season {
            if self.season.is_some_and(|s| s != season) {
                // 「第三季 … S01E49」：标题写明本季，SxxEyy 却按全系列连续编号，只接受偏移换算
                return if named_season.is_some() && named_season == self.season {
                    [None, shift()]
                } else {
                    [None, None]
                };
            }
            // 分割放送的第二部分常按第一季接续编号（S01E14 即第 2 部分第 1 集）：本季编号放不下时按偏移换算
            return if fits(raw) { [Some(raw), None] } else { [None, shift()] };
        }
        [fits(raw).then_some(raw), shift()]
    }

    /// 编号确定属于前面的季或部分：偏移与总集数都已知，单集编号不超过偏移，且既不是本番集号、换算后也不是
    /// （例如第 2 部分的番剧页里混入第 1 部分最后一集）。超出总集数的不算（Bangumi 可能还没补登集数），
    /// 合集与编号为 0 的也不算，仍留给用户判断。
    pub fn outside(self, parsed: &ParsedRelease) -> bool {
        let Some(offset) = self.offset.filter(|o| *o > 0) else { return false };
        let in_earlier = parsed.numbered_range().is_some_and(|r| r.first > 0 && r.last <= offset);
        self.total.is_some_and(|t| t > 0) && !parsed.is_batch && in_earlier && self.interpretations(parsed) == [None, None]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::release_parser::parse_title;

    #[test]
    fn interprets_whole_range_and_explicit_season() {
        let numbering = Numbering {
            offset: Some(12),
            total: Some(13),
            season: Some(2),
        };
        let range = |first, last| Some(EpisodeRange { first, last });
        for (title, expected) in [
            ("13", [range(13, 13), range(1, 1)]),
            ("Show [13]", [range(13, 13), range(1, 1)]),
            ("Show [14]", [None, range(2, 2)]),
            ("Show [13–14]", [None, range(1, 2)]),
            ("Show S02E13", [range(13, 13), None]),
            ("Show S01E13", [None, None]),
            ("Show 第二季 S01E13", [None, range(1, 1)]),
            ("Show 第二季 S01E05", [None, None]),
        ] {
            assert_eq!(numbering.interpretations(&parse_title(title)), expected, "{title}");
        }
    }

    #[test]
    fn split_cour_numbering_and_foreign_episodes() {
        // 第 2 部分：Bangumi 上第 14–24 集记为本番第 1–11 集，标题不写季数
        let numbering = Numbering {
            offset: Some(13),
            total: Some(11),
            season: None,
        };
        let range = |n| Some(EpisodeRange { first: n, last: n });
        let parse = parse_title;
        let p = parse("[Nix-Raws] Chitose kun wa Ramune Bin no Naka S01E21 [CR WEB-DL 1080p AVC AAC]");
        assert_eq!(numbering.interpretations(&p), [None, range(8)]);
        assert!(!numbering.outside(&p));
        // 第 1 部分最后一集混进第 2 部分的番剧页
        let p = parse("[黒ネズミたち] 弹珠汽水瓶里的千岁同学 第二季 / Chitose-kun wa Ramune Bin no Naka Part 2 - 13 (ABEMA 1920x1080 AVC AAC MKV)");
        assert!(numbering.outside(&p));
        assert!(!numbering.outside(&parse("[黒ネズミたち] Chitose-kun wa Ramune Bin no Naka Part 2 - 14 (CR 1920x1080)")));
        assert!(!numbering.outside(&parse("[桜都字幕组] 弹珠汽水瓶里的千岁同学 第二季 [05][1080P]")));
        // 偏移未知、或编号超出总集数（Bangumi 可能未补登）时不下结论
        assert!(!Numbering { offset: None, ..numbering }.outside(&parse("Show [13]")));
        assert!(!numbering.outside(&parse("Show S01E25")));
    }
}
