//! 按番记住 mpv 里选的字幕 / 音轨：换集、下次播放时选回同一条（按轨道标题、语言、外挂与否匹配）。
//! 很多字幕组的 MKV 轨道只在标题里写「简日双语」、不填语言标签，只按 `--slang` 选不中，所以标题优先。

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::core::AppResult;
use crate::library::service::MediaFile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sub,
    Audio,
}

impl Kind {
    fn mpv_type(self) -> &'static str {
        match self {
            Kind::Sub => "sub",
            Kind::Audio => "audio",
        }
    }

    /// 选择轨道用的属性名
    pub fn property(self) -> &'static str {
        match self {
            Kind::Sub => "sid",
            Kind::Audio => "aid",
        }
    }

    fn column(self) -> &'static str {
        match self {
            Kind::Sub => "sub",
            Kind::Audio => "audio",
        }
    }
}

/// mpv `track-list` / `current-tracks/*` 里的一条轨道
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MpvTrack {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub selected: bool,
    /// 外挂字幕的文件路径（`sub-add` 时给的路径）
    #[serde(default, rename = "external-filename")]
    pub external_filename: Option<String>,
}

/// 记住的选择：关闭字幕，或一条轨道的特征
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    Off,
    Track {
        title: Option<String>,
        lang: Option<String>,
        external: bool,
    },
}

/// 外挂字幕的标题是文件名，每集都不同：去掉视频文件名部分，只留 `.zh-Hans.ass` 这样的后缀
fn normalized_title(t: &MpvTrack, video_stem: &str) -> Option<String> {
    let title = t.title.as_deref()?.trim();
    if t.external {
        return Some(title.strip_prefix(video_stem).unwrap_or(title).to_owned());
    }
    (!title.is_empty()).then(|| title.to_owned())
}

impl Choice {
    pub fn of(track: Option<&MpvTrack>, video_stem: &str) -> Self {
        match track {
            None => Choice::Off,
            Some(t) => Choice::Track {
                title: normalized_title(t, video_stem),
                lang: t.lang.clone().filter(|l| !l.is_empty()),
                external: t.external,
            },
        }
    }
}

/// 在新文件的轨道里找最像记住的那条；`Some(None)` 表示关闭（字幕），`None` 表示找不到、保持 mpv 的默认选择
pub fn pick(tracks: &[MpvTrack], kind: Kind, choice: &Choice, video_stem: &str) -> Option<Option<i64>> {
    let Choice::Track { title, lang, external } = choice else {
        return (kind == Kind::Sub).then_some(None);
    };
    tracks
        .iter()
        .filter(|t| t.kind == kind.mpv_type())
        .filter_map(|t| {
            let same_title = title.is_some() && normalized_title(t, video_stem) == *title;
            let same_lang = lang.is_some() && t.lang.as_ref().filter(|l| !l.is_empty()) == lang.as_ref();
            if !same_title && !same_lang {
                return None;
            }
            let score = u8::from(same_title) * 4 + u8::from(same_lang) * 2 + u8::from(t.external == *external);
            Some((score, -t.id, t.id))
        })
        .max()
        .map(|(_, _, id)| Some(id))
}

/// 记忆按番区分：有番剧 ID 用 ID，未识别的本地番剧用标题
pub fn series_key(f: &MediaFile) -> String {
    match f.anime_id {
        Some(id) => format!("a:{id}"),
        None => format!("t:{}", f.title),
    }
}

pub async fn load(db: &SqlitePool, key: &str) -> AppResult<(Option<Choice>, Option<Choice>)> {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as("SELECT sub, audio FROM track_pref WHERE series_key = ?")
        .bind(key)
        .fetch_optional(db)
        .await?;
    let parse = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Choice>(&s).ok());
    Ok(row.map(|(s, a)| (parse(s), parse(a))).unwrap_or_default())
}

pub async fn save(db: &SqlitePool, key: &str, kind: Kind, choice: &Choice) -> AppResult<()> {
    let col = kind.column();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO track_pref (series_key, {col}) VALUES (?, ?)
         ON CONFLICT(series_key) DO UPDATE SET {col} = excluded.{col}, updated_at = CURRENT_TIMESTAMP"
    )))
    .bind(key)
    .bind(serde_json::to_string(choice)?)
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: i64, kind: &str, title: Option<&str>, lang: Option<&str>, external: bool) -> MpvTrack {
        MpvTrack {
            external_filename: None,
            id,
            kind: kind.into(),
            title: title.map(Into::into),
            lang: lang.map(Into::into),
            external,
            codec: None,
            selected: false,
        }
    }

    #[test]
    fn picks_by_title_then_language() {
        let tracks = [
            track(1, "sub", Some("简体中文"), None, false),
            track(2, "sub", Some("繁日双语"), None, false),
            track(3, "sub", None, Some("chi"), false),
            track(1, "audio", None, Some("jpn"), false),
        ];
        let want = Choice::Track {
            title: Some("繁日双语".into()),
            lang: None,
            external: false,
        };
        assert_eq!(pick(&tracks, Kind::Sub, &want, "x"), Some(Some(2)), "只写在标题里的语言按标题匹配");
        let lang_only = Choice::Track {
            title: None,
            lang: Some("chi".into()),
            external: false,
        };
        assert_eq!(pick(&tracks, Kind::Sub, &lang_only, "x"), Some(Some(3)));
        assert_eq!(pick(&tracks, Kind::Sub, &Choice::Off, "x"), Some(None), "记住了关闭字幕");
        assert_eq!(pick(&tracks, Kind::Audio, &Choice::Off, "x"), None, "音轨不能关");
        let missing = Choice::Track {
            title: Some("英文".into()),
            lang: None,
            external: false,
        };
        assert_eq!(pick(&tracks, Kind::Sub, &missing, "x"), None, "找不到时保持默认");
    }

    #[test]
    fn external_titles_ignore_episode_name() {
        let ep1 = track(5, "sub", Some("番 - S01E01.zh-Hant.ass"), None, true);
        let remembered = Choice::of(Some(&ep1), "番 - S01E01");
        assert_eq!(
            remembered,
            Choice::Track {
                title: Some(".zh-Hant.ass".into()),
                lang: None,
                external: true
            }
        );
        let ep2 = [
            track(4, "sub", Some("番 - S01E02.zh-Hans.ass"), None, true),
            track(5, "sub", Some("番 - S01E02.zh-Hant.ass"), None, true),
        ];
        assert_eq!(pick(&ep2, Kind::Sub, &remembered, "番 - S01E02"), Some(Some(5)));
    }

    #[tokio::test]
    async fn saves_per_series() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = crate::database::connect(&tmp.path().join("t.db")).await.expect("db");
        save(&db, "a:1", Kind::Sub, &Choice::Off).await.expect("save");
        let audio = Choice::Track {
            title: None,
            lang: Some("jpn".into()),
            external: false,
        };
        save(&db, "a:1", Kind::Audio, &audio).await.expect("save");
        assert_eq!(load(&db, "a:1").await.expect("load"), (Some(Choice::Off), Some(audio)));
        assert_eq!(load(&db, "a:2").await.expect("load"), (None, None));
    }
}
