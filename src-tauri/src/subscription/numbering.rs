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
        if let Some(season) = parsed.season {
            return [((self.season.is_none_or(|s| s == season)) && fits(raw)).then_some(raw), None];
        }
        let absolute = self.offset.filter(|o| *o > 0).and_then(|offset| {
            let shifted = EpisodeRange {
                first: raw.first - offset,
                last: raw.last - offset,
            };
            fits(shifted).then_some(shifted)
        });
        [fits(raw).then_some(raw), absolute]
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
        ] {
            assert_eq!(numbering.interpretations(&parse_title(title)), expected, "{title}");
        }
    }
}
