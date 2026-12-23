//! 账号同步的合并规则（ADR 0012）。只有纯计算，不碰数据库和网络。
//!
//! 每一项有三份内容：本机现在的、上次合并后本机的（`base`）、云端的。本机相对 `base` 改过的保留本机的，
//! 其余用云端的；从没合并过时没有 `base`，两边都有内容就以云端为准，只在一边改过默认值时用改过的那边。
//! 取消追番优先于别处的修改；从没合并过的追番绝不会因为云端「已取消」而被删掉。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub type Data = Map<String, Value>;

/// 追番设置按组合并：同一组里的字段互相关联，不能各取一半
const GROUPS: [&[&str]; 6] = [
    &["status", "archivedAt"],
    &["groupName", "pinnedVersion", "resolution", "subtitle", "acceptedDowngrade"],
    &["startEpisode", "skippedEpisodes", RANGE_CONFIRMED],
    &["includeWords", "excludeWords", "includeAny"],
    &["keyword"],
    &["episodeOffset"],
];

const RANGE_CONFIRMED: &str = "rangeConfirmed";
/// 用过自定义 RSS。地址里可能有私人密钥，只同步「用过」这一点，让其他设备提示重新填写
pub const CUSTOM_FEED: &str = "customFeed";
/// 番剧资料与追番时间随追番附带，不参与比较
pub const ANIME: &str = "anime";
pub const FOLLOWED_AT: &str = "followedAt";

fn default_value(key: &str, data: &Data) -> Value {
    match key {
        "status" => json!("active"),
        "skippedEpisodes" | "includeWords" | "excludeWords" | "acceptedDowngrade" => json!(""),
        RANGE_CONFIRMED | "includeAny" | CUSTOM_FEED => json!(false),
        // 没改过的搜索关键字就是番名
        "keyword" => {
            let name = |k: &str| data.get(ANIME).and_then(|a| a[k].as_str()).map(str::trim).filter(|s| !s.is_empty());
            name("nameCn").or_else(|| name("name")).map_or(Value::Null, |s| json!(s))
        }
        _ => Value::Null,
    }
}

pub fn field(data: &Data, key: &str) -> Value {
    data.get(key).filter(|v| !v.is_null()).cloned().unwrap_or_else(|| default_value(key, data))
}

fn same_group(a: &Data, b: &Data, keys: &[&str]) -> bool {
    keys.iter().all(|k| field(a, k) == field(b, k))
}

/// 有没有改过默认值。「范围已确认」不算：资源库模式追的番一开始就是已确认，没选过范围
fn is_default(data: &Data, keys: &[&str]) -> bool {
    keys.iter().filter(|k| **k != RANGE_CONFIRMED).all(|k| field(data, k) == default_value(k, data))
}

/// 本机确认过范围而云端还没有
fn only_local_confirmed(local: &Data, remote: &Data, keys: &[&str]) -> bool {
    keys.contains(&RANGE_CONFIRMED) && field(local, RANGE_CONFIRMED) == json!(true) && field(remote, RANGE_CONFIRMED) != json!(true)
}

pub fn custom_feed(data: &Data) -> bool {
    field(data, CUSTOM_FEED) == json!(true)
}

/// 追番设置是否一样
pub fn same_settings(a: &Data, b: &Data) -> bool {
    GROUPS.iter().all(|g| same_group(a, b, g))
}

/// 两份追番内容是否一样（不看番剧资料与追番时间）
pub fn same_follow(a: &Data, b: &Data) -> bool {
    same_settings(a, b) && custom_feed(a) == custom_feed(b)
}

/// 上次合并的结果
#[derive(Debug, Clone, Copy)]
pub enum Base<'a> {
    /// 从没合并过
    Never,
    /// 当时是「没有追番」
    Deleted,
    Kept(&'a Data),
}

#[derive(Debug, PartialEq)]
pub enum Follow {
    /// 两边都不追（或都没有）
    None,
    Keep {
        data: Data,
        /// 云端还没有这些内容，要提交
        push: bool,
        /// 本机的改动所在的组，提交成功之前仍算「改过」
        local_groups: Vec<usize>,
    },
}

pub fn follow(local: Option<&Data>, base: Base, remote: Option<&Data>) -> Follow {
    match (local, base, remote) {
        // 本机取消了追番，或两边都没有
        (None, Base::Kept(_), _) | (None, _, None) => Follow::None,
        // 别处新追的
        (None, _, Some(r)) => Follow::Keep {
            data: r.clone(),
            push: false,
            local_groups: Vec::new(),
        },
        // 别处取消了
        (Some(_), Base::Kept(_), None) => Follow::None,
        // 云端没有，或取消之后本机又追了
        (Some(l), _, None) => Follow::Keep {
            data: l.clone(),
            push: true,
            local_groups: (0..GROUPS.len()).collect(),
        },
        (Some(l), base, Some(r)) => {
            let mut data = r.clone();
            let mut local_groups = Vec::new();
            for (i, keys) in GROUPS.iter().enumerate() {
                let changed = match base {
                    // 两边改成了一样的，或上次提交成功但回应丢了：已经一致，不再算本机的改动
                    Base::Kept(b) => !same_group(l, b, keys) && !same_group(l, r, keys),
                    // 第一次合并：本机改过默认值而云端没有，才用本机的
                    _ => is_default(r, keys) && (!is_default(l, keys) || only_local_confirmed(l, r, keys)),
                };
                if changed {
                    for k in *keys {
                        data.insert((*k).to_owned(), field(l, k));
                    }
                    local_groups.push(i);
                }
            }
            if custom_feed(l) {
                data.insert(CUSTOM_FEED.into(), json!(true));
            }
            let push = !same_follow(&data, r);
            Follow::Keep { data, push, local_groups }
        }
    }
}

/// 提交后没收到回应，云端又有了更新的版本：是不是先存下了我们的，别处再接着改的。`seen` 是提交时见过的云端内容。
/// 我们改过的组都不再是旧内容，就当作存下过；内容与旧的一样而版本更新，说明中间存过又被改回来
/// （服务端不为相同内容增加版本）
pub fn was_saved(remote: &Data, sent: &Data, seen: &Data) -> bool {
    let mut changed = GROUPS.iter().filter(|g| !same_group(sent, seen, g)).peekable();
    changed.peek().is_some() && (same_follow(remote, seen) || changed.all(|g| !same_group(remote, seen, g)))
}

/// 合并后要记下的 `base`：应用之后的本机内容；本机改过、还没提交成功的组保留旧值，下次仍认得出来
pub fn next_base(applied: &Data, base: Base, remote: &Data, local_groups: &[usize]) -> Data {
    let mut next = applied.clone();
    for i in local_groups {
        for k in GROUPS[*i] {
            let old = match base {
                Base::Kept(b) => field(b, k),
                _ => field(remote, k),
            };
            next.insert((*k).to_owned(), old);
        }
    }
    if custom_feed(applied) && !custom_feed(remote) {
        next.insert(CUSTOM_FEED.into(), json!(false));
    }
    next
}

/// 一集的进度。时间是 Unix 毫秒
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub updated_at: i64,
}

impl Progress {
    /// 用户标为未看（或从没看过）
    pub fn is_reset(&self) -> bool {
        !self.finished && self.position <= 0.0
    }

    /// 看到的位置是否一样；只差保存时间不算不同，免得来回提交
    pub fn same(&self, other: &Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() < 0.5;
        self.finished == other.finished
            && near(self.position, other.position)
            && match (self.duration, other.duration) {
                (Some(a), Some(b)) => near(a, b),
                (a, b) => a.is_some() == b.is_some(),
            }
    }

    /// 去掉离谱的数值；别的设备时钟快了时，不让它一直压着之后的进度
    pub fn sanitized(mut self, now: i64) -> Self {
        let valid = |v: f64| v.is_finite() && (0.0..=1_000_000.0).contains(&v);
        if !valid(self.position) {
            self.position = 0.0;
        }
        self.duration = self.duration.filter(|d| valid(*d) && *d > 0.0);
        self.updated_at = self.updated_at.clamp(0, now);
        self
    }
}

/// 位置取较新的一份。「已看」只有明确标为未看才撤销：`base` 是上次合并时云端的「已看」，
/// 本机与它不同就是本机改过；从没合并过时，任一边看过都算，除非较新的那份是「标为未看」
pub fn progress(local: &Progress, base: Option<bool>, remote: &Progress) -> Progress {
    let newer = if local.updated_at > remote.updated_at { local } else { remote };
    let older = if local.updated_at > remote.updated_at { remote } else { local };
    let finished = match base {
        Some(b) if local.finished != b => local.finished,
        Some(_) => remote.finished,
        None => newer.finished || (older.finished && !newer.is_reset()),
    };
    // 「已看」的归属和位置的归属可能不是同一份：被标为未看的那一份从头开始
    let position = if base.is_some() && !finished && newer.finished { 0.0 } else { newer.position };
    Progress {
        position,
        duration: newer.duration.or(if newer.is_reset() { None } else { older.duration }),
        finished,
        updated_at: newer.updated_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(v: Value) -> Data {
        let mut d = v.as_object().unwrap().clone();
        d.entry(ANIME).or_insert(json!({"name": "n", "nameCn": "番"}));
        d
    }

    fn keep(f: Follow) -> (Data, bool, Vec<usize>) {
        match f {
            Follow::Keep { data, push, local_groups } => (data, push, local_groups),
            Follow::None => panic!("应保留追番"),
        }
    }

    #[test]
    fn unfollow_wins_but_never_on_first_merge() {
        let (l, r) = (data(json!({"keyword": "番"})), data(json!({"groupName": "甲"})));
        assert_eq!(follow(None, Base::Kept(&l), Some(&r)), Follow::None, "本机取消，即使别处同时改过");
        assert_eq!(follow(Some(&r), Base::Kept(&l), None), Follow::None, "别处取消，即使本机改过");
        assert!(keep(follow(Some(&l), Base::Never, None)).1, "第一次合并：云端取消过的不删本机的");
        assert!(keep(follow(Some(&l), Base::Deleted, None)).1, "取消之后又追了");
        assert!(!keep(follow(None, Base::Deleted, Some(&r))).1, "别处取消后又追了");
        assert_eq!(follow(None, Base::Never, None), Follow::None);
    }

    #[test]
    fn same_change_on_both_sides_is_settled() {
        let base = data(json!({"status": "active"}));
        let paused = data(json!({"status": "paused"}));
        let (d, push, groups) = keep(follow(Some(&paused), Base::Kept(&base), Some(&paused)));
        assert!(!push && groups.is_empty());
        let next = next_base(&d, Base::Kept(&base), &paused, &groups);
        let (d, push, _) = keep(follow(Some(&d), Base::Kept(&next), Some(&base)));
        assert!(!push && d["status"] == "active", "之后别处的修改照常生效");
    }

    #[test]
    fn first_merge_keeps_the_side_that_chose_a_range() {
        let plain = data(json!({"rangeConfirmed": true}));
        let chosen = data(json!({"rangeConfirmed": true, "startEpisode": 7}));
        let unconfirmed = data(json!({"rangeConfirmed": false}));
        let merged = |l: &Data, r: &Data| {
            let (d, push, _) = keep(follow(Some(l), Base::Never, Some(r)));
            (field(&d, "startEpisode"), field(&d, "rangeConfirmed"), push)
        };
        assert_eq!(merged(&chosen, &plain), (json!(7), json!(true), true));
        assert_eq!(merged(&plain, &chosen), (json!(7), json!(true), false));
        assert_eq!(merged(&plain, &unconfirmed), (Value::Null, json!(true), true), "本机确认过的不退回未确认");
        assert_eq!(merged(&unconfirmed, &plain), (Value::Null, json!(true), false));
    }

    #[test]
    fn groups_merge_independently() {
        let base = data(json!({"groupName": "甲", "status": "active"}));
        let local = data(json!({"groupName": "甲", "status": "paused"}));
        let remote = data(json!({"groupName": "乙", "resolution": "1080p", "status": "active", "future": 1}));
        let (d, push, groups) = keep(follow(Some(&local), Base::Kept(&base), Some(&remote)));
        assert_eq!(
            (&d["groupName"], &d["resolution"], &d["status"]),
            (&json!("乙"), &json!("1080p"), &json!("paused"))
        );
        assert_eq!(d["future"], 1, "新版本才有的字段原样保留");
        assert!(push && groups == [0]);
        // 提交成功之前，暂停仍算本机的改动
        let applied = data(json!({"groupName": "乙", "resolution": "1080p", "status": "paused"}));
        let next = next_base(&applied, Base::Kept(&base), &remote, &groups);
        let (d, push, _) = keep(follow(Some(&applied), Base::Kept(&next), Some(&remote)));
        assert!(push && d["status"] == "paused" && d["groupName"] == "乙");
        // 两边改了同一组：以本机为准
        let mine = data(json!({"groupName": "丙"}));
        assert_eq!(keep(follow(Some(&mine), Base::Kept(&base), Some(&remote))).0["groupName"], "丙");
    }

    #[test]
    fn first_merge_prefers_customized_side_then_cloud() {
        let local = data(json!({"groupName": "甲", "startEpisode": 3, "keyword": "番"}));
        let remote = data(json!({"groupName": "乙", "keyword": "别名"}));
        let (d, push, groups) = keep(follow(Some(&local), Base::Never, Some(&remote)));
        assert_eq!((&d["groupName"], &d["startEpisode"], &d["keyword"]), (&json!("乙"), &json!(3), &json!("别名")));
        assert!(push);
        let next = next_base(&d, Base::Never, &remote, &groups);
        assert!(keep(follow(Some(&d), Base::Kept(&next), Some(&remote))).1, "没提交成功前下次还会提交");
        let same = keep(follow(Some(&remote), Base::Never, Some(&remote)));
        assert!(!same.1, "一样就不提交");
    }

    #[test]
    fn custom_feed_flag_is_sticky() {
        let (l, r) = (data(json!({})), data(json!({"customFeed": true})));
        let (d, push, _) = keep(follow(Some(&l), Base::Kept(&l), Some(&r)));
        assert!(!push && d[CUSTOM_FEED] == true, "这台设备没填地址不算改动");
        assert!(keep(follow(Some(&r), Base::Kept(&r), Some(&l))).1);
    }

    fn p(position: f64, finished: bool, at: i64) -> Progress {
        Progress {
            position,
            duration: Some(1400.0),
            finished,
            updated_at: at,
        }
    }

    #[test]
    fn newer_position_wins_and_watched_is_sticky() {
        let reset = Progress {
            position: 0.0,
            duration: None,
            finished: false,
            updated_at: 9,
        };
        assert_eq!(progress(&p(300.0, false, 5), None, &p(100.0, false, 3)).position, 300.0);
        assert_eq!(progress(&p(300.0, false, 2), None, &p(100.0, false, 3)).position, 100.0);
        assert!(progress(&p(0.0, true, 1), None, &p(100.0, false, 3)).finished, "看过的重新看，仍算看过");
        assert!(!progress(&p(0.0, true, 1), None, &reset).finished, "较新的「标为未看」有效");
        assert!(progress(&p(0.0, true, 10), None, &reset).finished, "标为未看之后又看完了");
        // 有上次合并的结果时，不看时钟也认得出是谁改的
        assert!(!progress(&reset, Some(true), &p(0.0, true, 99)).finished, "本机标为未看，别处时钟快也有效");
        assert!(!progress(&p(0.0, true, 99), Some(true), &reset).finished, "别处标为未看");
        assert_eq!(progress(&p(500.0, true, 99), Some(true), &reset).position, 0.0);
        assert!(progress(&p(0.0, true, 5), Some(false), &p(60.0, false, 99)).finished);
    }

    #[test]
    fn progress_from_other_devices_is_sanitized() {
        let odd: Progress = serde_json::from_value(json!({"position": -5, "duration": 0, "updatedAt": 999})).unwrap();
        let s = odd.sanitized(100);
        assert_eq!((s.position, s.duration, s.updated_at), (0.0, None, 100));
        assert!(p(10.0, false, 1).same(&p(10.2, false, 9)));
        assert!(!p(10.0, false, 1).same(&p(10.0, true, 1)));
    }
}
