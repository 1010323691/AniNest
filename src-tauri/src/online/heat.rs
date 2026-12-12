//! 候选资源热度。优先读取 RSS，仅对磁力链接已经声明的公开 tracker 查询一次。
//! 返回的做种人数是来源统计，不等同于本机已连接的节点数。
use std::time::Duration;

use crate::core::host::Host;
use crate::subscription::service::FoundRelease;

pub async fn seeds(host: &Host, release: &FoundRelease) -> Option<u32> {
    if release.seeds.is_some() || release.site.is_none() {
        return release.seeds;
    }
    let (url, hash) = scrape_request(&release.torrent_url, release.info_hash.as_deref()?)?;
    let data = tokio::time::timeout(Duration::from_millis(950), host.http.tracker_scrape(&url)).await.ok()??;
    complete(&data, &hash)
}

fn scrape_request(magnet: &str, hex: &str) -> Option<(String, [u8; 20])> {
    let query = magnet.strip_prefix("magnet:?")?;
    if hex.len() != 40 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = [0; 20];
    let mut encoded = String::with_capacity(60);
    for (byte, pair) in hash.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        let pair = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(pair, 16).ok()?;
        encoded.push('%');
        encoded.push_str(pair);
    }

    // 不采用 RSS / 磁力链接提供的任意 URL，也不向其他 tracker 透露该哈希。
    let mut tracker = None;
    let mut matches_hash = false;
    let xt = format!("urn:btih:{hex}");
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "xt" if value.eq_ignore_ascii_case(&xt) => matches_hash = true,
            "tr" if tracker.is_none() => {
                tracker = match value.as_ref() {
                    "https://tracker.nekomi.cn/announce" | "https://tracker.nekomi.cn:443/announce" => Some("https://tracker.nekomi.cn/scrape"),
                    "https://t1.hloli.org/announce" | "https://t1.hloli.org:443/announce" => Some("https://t1.hloli.org/scrape"),
                    "https://tr.nyacat.pw/announce" | "https://tr.nyacat.pw:443/announce" => Some("https://tr.nyacat.pw/scrape"),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    let tracker = tracker?;
    matches_hash.then(|| (format!("{tracker}?info_hash={encoded}"), hash))
}

/// BEP 48 单哈希响应。仅接受对应哈希的整数统计字典，错误或未知格式返回无数据。
fn complete(data: &[u8], hash: &[u8; 20]) -> Option<u32> {
    let mut stats = data
        .strip_prefix(b"d5:filesd20:")?
        .strip_prefix(hash)?
        .strip_prefix(b"d")?
        .strip_suffix(b"eee")?;
    let mut seeds = None;
    while !stats.is_empty() {
        let colon = stats.iter().position(|&b| b == b':')?;
        let len = std::str::from_utf8(&stats[..colon]).ok()?.parse().ok()?;
        let (key, rest) = stats[colon + 1..].split_at_checked(len)?;
        let number = rest.strip_prefix(b"i")?;
        let end = number.iter().position(|&b| b == b'e')?;
        let value = std::str::from_utf8(&number[..end]).ok()?.parse::<u64>().ok()?;
        if key == b"complete" {
            seeds = Some(u32::try_from(value).ok()?);
        }
        stats = &number[end + 1..];
    }
    seeds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_scrape_a_listed_public_tracker_for_the_same_hash() {
        let hex = "ff".repeat(20);
        let magnet = format!("magnet:?xt=urn:btih:{hex}&tr=");
        for tr in [
            "http://127.0.0.1/announce",
            "https://tracker.nekomi.cn/announce?passkey=a",
            "https://unknown.example/announce",
        ] {
            assert!(scrape_request(&format!("{magnet}{tr}"), &hex).is_none());
        }
        let link = format!("{magnet}https%3A%2F%2Ftracker.nekomi.cn%3A443%2Fannounce");
        assert!(scrape_request(&link, &"00".repeat(20)).is_none());
        let (url, hash) = scrape_request(&link, &hex).unwrap();
        assert_eq!(hash, [255; 20]);
        assert_eq!(url, format!("https://tracker.nekomi.cn/scrape?info_hash={}", "%ff".repeat(20)));
    }

    #[test]
    fn scrape_matches_binary_key_and_distinguishes_missing_from_zero() {
        let hash = [0xff; 20];
        let response = [b"d5:filesd20:".as_slice(), &hash, b"d8:completei0e10:downloadedi2e10:incompletei3eeee"].concat();
        assert_eq!(complete(&response, &hash), Some(0));
        assert_eq!(complete(&response, &[0; 20]), None);
        for n in 0..response.len() {
            assert_eq!(complete(&response[..n], &hash), None);
        }
    }
}
