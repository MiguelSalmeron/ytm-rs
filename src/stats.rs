//! Listening stats from the MIMUSIC cloud RPCs.
//!
//! Parameter names match `MimusicCloud.statsBounds` / `statsSummary` / `statsTop` and the
//! SQL in `mimusic-recaps-sync` plus `stats_top_by_device`. Dates are local civil dates.
//! `p_to` is exclusive. `p_tz` is an IANA name (`America/Managua`), the same cut the
//! RPC uses for `daily`.

use std::collections::BTreeMap;

use jiff::civil::{Date, Weekday};
use jiff::ToSpan;
use serde_json::{Value, json};

/// How many rows the page shows, and what `stats_top*` is asked for when the device RPC exists.
pub const TOP_LIMIT: i64 = 20;
/// One page of `stats_top` when `stats_top_by_device` is not installed. Then filtered locally.
pub const FALLBACK_LIMIT: i64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Week,
    Month,
    Half,
    Year,
}

/// Sidebar / chip filter. TV is only in the percentage split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceFilter {
    All,
    Phone,
    Laptop,
}

/// Inclusive `from` and exclusive `to`, both `YYYY-MM-DD` in the civil calendar of `today`.
///
/// The week is Android's `TemporalAdjusters.previousOrSame` plus seven days
/// (`RecapPeriods.weekOf`, `statToPeriod`, `StatsScreen`). Those call
/// `WeekFields.of(Locale.getDefault()).firstDayOfWeek`, so a Spanish phone and an
/// English laptop would not share a window. `MimusicTime` does not pick the weekday.
/// This pins Monday, the first day that `WeekFields` gives `es`, and ignores the app
/// language, so Cel and Laptop send the same `p_from` / `p_to`.
pub fn period_dates(period: Period, today: Date) -> Option<(String, String)> {
    let (from, to) = period_window(period, today)?;
    Some((ymd(from), ymd(to)))
}

pub fn period_window(period: Period, today: Date) -> Option<(Date, Date)> {
    let (from, to) = match period {
        Period::Week => {
            let back = days_since_monday(today.weekday());
            let from = today.checked_sub(i64::from(back).days()).ok()?;
            (from, from.checked_add(7.days()).ok()?)
        }
        Period::Month => {
            let from = today.first_of_month();
            (from, from.checked_add(1.months()).ok()?)
        }
        Period::Half => {
            let month: i8 = if today.month() <= 6 { 1 } else { 7 };
            let from = Date::new(today.year(), month, 1).ok()?;
            (from, from.checked_add(6.months()).ok()?)
        }
        Period::Year => {
            let from = Date::new(today.year(), 1, 1).ok()?;
            (from, from.checked_add(1.years()).ok()?)
        }
    };
    Some((from, to))
}

/// IANA name and today's civil date in that zone. `UTC` when the zone has no name.
pub fn local_today() -> (String, Date) {
    let zoned = jiff::Zoned::now();
    let tz = zoned.time_zone().iana_name().unwrap_or("UTC").to_owned();
    (tz, zoned.date())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    pub plays: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceShare {
    pub phone_pct: i32,
    pub laptop_pct: i32,
    pub tv_pct: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub total_ms: i64,
    pub plays: i64,
    pub unique_songs: i64,
    pub unique_artists: i64,
    pub unique_albums: i64,
    pub by_device: Vec<(String, i64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopItem {
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub thumbnail_url: Option<String>,
    pub play_ms: i64,
    pub plays: i64,
    pub devices: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub summary: Summary,
    pub songs: Vec<TopItem>,
    pub artists: Vec<TopItem>,
    /// `stats_bounds` reported no rows at all (not just an empty period).
    pub account_empty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Query {
    pub period: Period,
    pub device: DeviceFilter,
    pub exclude_videos: bool,
}

pub fn bounds_params(device: DeviceFilter, exclude: bool) -> Value {
    json!({"p_device_label":canonical_label(device),"p_exclude_videos":exclude})
}

/// Local civil window: `p_from` inclusive, `p_to` exclusive, `p_tz` an IANA name.
#[derive(Clone, Copy)]
pub struct Dates<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub tz: &'a str,
}

pub fn summary_params(dates: Dates<'_>, exclude_videos: bool, device: DeviceFilter) -> Value {
    json!({
        "p_device_label": canonical_label(device),
        "p_from": dates.from,
        "p_to": dates.to,
        "p_tz": dates.tz,
        "p_exclude_videos": exclude_videos,
    })
}

pub fn top_params(kind: &str, dates: Dates<'_>, limit: i64, offset: i64, exclude_videos: bool) -> Value {
    json!({
        "p_kind": kind,
        "p_from": dates.from,
        "p_to": dates.to,
        "p_tz": dates.tz,
        "p_limit": limit,
        "p_offset": offset,
        "p_exclude_videos": exclude_videos,
    })
}

/// `device` `None` is JSON null (`p_device_label`), which the RPC treats as every device.
pub fn top_by_device_params(kind: &str, dates: Dates<'_>, limit: i64, offset: i64, exclude_videos: bool, device: Option<&str>) -> Value {
    let mut body = top_params(kind, dates, limit, offset, exclude_videos);
    body.as_object_mut().expect("object").insert("p_device_label".into(), match device {
        Some(label) => Value::String(label.to_owned()),
        None => Value::Null,
    });
    body
}

/// Stored `device_label` after `normalize_device_label`: only `phone`, `desktop`, `tv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceBucket {
    Phone,
    Laptop,
    Tv,
}

pub fn device_bucket(label: &str) -> Option<DeviceBucket> {
    match label {
        "phone" => Some(DeviceBucket::Phone),
        "desktop" => Some(DeviceBucket::Laptop),
        "tv" => Some(DeviceBucket::Tv),
        _ => None,
    }
}

pub fn canonical_label(filter: DeviceFilter) -> Option<&'static str> {
    match filter {
        DeviceFilter::All => None,
        DeviceFilter::Phone => Some("phone"),
        DeviceFilter::Laptop => Some("desktop"),
    }
}

pub fn parse_bounds(text: &str) -> Result<Bounds, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let obj = root.as_object().ok_or_else(|| "stats_bounds is not an object".to_owned())?;
    Ok(Bounds {
        first_at: obj.get("first_at").and_then(json_str),
        last_at: obj.get("last_at").and_then(json_str),
        plays: obj.get("plays").map(json_i64).unwrap_or(0),
    })
}

pub fn parse_summary(text: &str) -> Result<Summary, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let obj = root.as_object().ok_or_else(|| "stats_summary is not an object".to_owned())?;
    let by_device = obj
        .get("by_device")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let o = row.as_object()?;
                    let device = o.get("device").and_then(json_str)?;
                    Some((device, o.get("ms").map(json_i64).unwrap_or(0)))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Summary {
        total_ms: obj.get("total_ms").map(json_i64).unwrap_or(0),
        plays: obj.get("plays").map(json_i64).unwrap_or(0),
        unique_songs: obj.get("unique_songs").map(json_i64).unwrap_or(0),
        unique_artists: obj.get("unique_artists").map(json_i64).unwrap_or(0),
        unique_albums: obj.get("unique_albums").map(json_i64).unwrap_or(0),
        by_device,
    })
}

pub fn parse_top(text: &str) -> Result<Vec<TopItem>, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let rows = root.as_array().ok_or_else(|| "stats_top is not an array".to_owned())?;
    Ok(rows.iter().filter_map(parse_top_item).collect())
}

/// PostgREST when the function is missing: `PGRST202`, or Postgres `42883` naming it.
pub fn missing_device_rpc(body: &str) -> bool {
    let json = body.find('{').map(|i| &body[i..]).unwrap_or(body);
    let Ok(root) = serde_json::from_str::<Value>(json) else { return false };
    let code = root.get("code").and_then(json_str).unwrap_or_default();
    code == "PGRST202" || (code == "42883" && body.contains("stats_top_by_device"))
}

pub fn share(summary: &Summary) -> DeviceShare {
    let global = summary.by_device.iter().map(|(_, ms)| *ms).sum();
    DeviceShare {
        phone_pct: percent(bucket_ms(summary, DeviceFilter::Phone), global),
        laptop_pct: percent(bucket_ms(summary, DeviceFilter::Laptop), global),
        tv_pct: percent(tv_ms(summary), global),
    }
}

pub fn minutes(ms: i64) -> i64 {
    if ms <= 0 { 0 } else { (ms / 60_000).max(1) }
}

/// Keep rows that have time on `filter`, ranked by that time. `All` keeps the RPC order.
pub fn filter_top(items: &[TopItem], filter: DeviceFilter) -> Vec<TopItem> {
    if filter == DeviceFilter::All {
        return items.iter().take(TOP_LIMIT as usize).cloned().collect();
    }
    let mut rows: Vec<TopItem> = items
        .iter()
        .filter_map(|item| {
            let ms = item_ms(item, filter);
            (ms > 0).then(|| TopItem { play_ms: ms, ..item.clone() })
        })
        .collect();
    rows.sort_by(|a, b| b.play_ms.cmp(&a.play_ms).then_with(|| a.key.cmp(&b.key)));
    rows.truncate(TOP_LIMIT as usize);
    rows
}

pub fn is_empty(summary: &Summary) -> bool {
    summary.total_ms <= 0 && summary.unique_songs <= 0
}

fn parse_top_item(row: &Value) -> Option<TopItem> {
    let o = row.as_object()?;
    let key = o.get("key").and_then(json_str)?;
    let devices = match o.get("devices") {
        Some(Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), json_i64(v))).collect(),
        _ => BTreeMap::new(),
    };
    Some(TopItem {
        key,
        title: o.get("title").and_then(json_str).unwrap_or_default(),
        subtitle: o.get("subtitle").and_then(json_str).unwrap_or_default(),
        thumbnail_url: o.get("thumbnail_url").and_then(json_str).filter(|s| !s.is_empty()),
        play_ms: o.get("play_ms").map(json_i64).unwrap_or(0),
        plays: o.get("plays").map(json_i64).unwrap_or(0),
        devices,
    })
}

fn wanted_bucket(filter: DeviceFilter) -> DeviceBucket {
    match filter {
        DeviceFilter::Phone => DeviceBucket::Phone,
        DeviceFilter::Laptop => DeviceBucket::Laptop,
        DeviceFilter::All => DeviceBucket::Phone,
    }
}

fn bucket_ms(summary: &Summary, filter: DeviceFilter) -> i64 {
    let want = wanted_bucket(filter);
    summary.by_device.iter().filter(|(label, _)| device_bucket(label) == Some(want)).map(|(_, ms)| *ms).sum()
}

fn tv_ms(summary: &Summary) -> i64 {
    summary.by_device.iter().filter(|(label, _)| device_bucket(label) == Some(DeviceBucket::Tv)).map(|(_, ms)| *ms).sum()
}

fn item_ms(item: &TopItem, filter: DeviceFilter) -> i64 {
    let want = wanted_bucket(filter);
    item.devices.iter().filter(|(label, _)| device_bucket(label) == Some(want)).map(|(_, ms)| *ms).sum()
}

fn percent(ms: i64, total: i64) -> i32 {
    if total <= 0 || ms <= 0 {
        return 0;
    }
    let pct = (100.0 * ms as f64 / total as f64).round();
    pct.clamp(0.0, 100.0) as i32
}

fn json_i64(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_u64().and_then(|n| i64::try_from(n).ok())).or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0)
}

fn json_str(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => n.as_i64().map(|n| n.to_string()),
        Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

fn ymd(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// Days back to Monday, matching `previousOrSame(DayOfWeek.MONDAY)` (Monday stays).
fn days_since_monday(weekday: Weekday) -> i16 {
    (weekday as i16) - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i16, m: i8, d: i8) -> Date {
        Date::new(y, m, d).unwrap()
    }

    #[test]
    fn periods_are_local_half_open_dates() {
        let today = date(2026, 12, 15);
        assert_eq!(period_dates(Period::Week, today).unwrap(), ("2026-12-14".into(), "2026-12-21".into()));
        assert_eq!(period_dates(Period::Month, today).unwrap(), ("2026-12-01".into(), "2027-01-01".into()));
        assert_eq!(period_dates(Period::Half, today).unwrap(), ("2026-07-01".into(), "2027-01-01".into()));
        assert_eq!(period_dates(Period::Half, date(2026, 3, 1)).unwrap(), ("2026-01-01".into(), "2026-07-01".into()));
        assert_eq!(period_dates(Period::Year, today).unwrap(), ("2026-01-01".into(), "2027-01-01".into()));
    }

    /// Same window Android's `RecapPeriodTest.weekStartFollowsFirstDayOfWeekOfLocale` gets for
    /// `es-ES`, and the same window on a Monday. No locale argument: Cel and Laptop match.
    #[test]
    fn this_week_starts_monday_like_the_phone() {
        // 2026-10-25 is a Sunday. es-ES weekOf → 2026-10-19 inclusive, 2026-10-26 exclusive.
        assert_eq!(period_dates(Period::Week, date(2026, 10, 25)).unwrap(), ("2026-10-19".into(), "2026-10-26".into()));
        assert_eq!(period_dates(Period::Week, date(2026, 10, 19)).unwrap(), ("2026-10-19".into(), "2026-10-26".into()));
        // 2026-12-14 is a Monday; 2026-12-13 is the Sunday before.
        assert_eq!(period_dates(Period::Week, date(2026, 12, 14)).unwrap(), ("2026-12-14".into(), "2026-12-21".into()));
        assert_eq!(period_dates(Period::Week, date(2026, 12, 13)).unwrap(), ("2026-12-07".into(), "2026-12-14".into()));
        assert_eq!(period_dates(Period::Week, date(2026, 3, 1)).unwrap(), ("2026-02-23".into(), "2026-03-02".into()));
    }

    #[test]
    fn rpc_bodies_use_the_android_parameter_names() {
        assert_eq!(bounds_params(DeviceFilter::Phone, true), json!({"p_device_label":"phone","p_exclude_videos":true}));
        let dates = Dates { from: "2026-12-01", to: "2027-01-01", tz: "America/Managua" };
        let summary = summary_params(dates, false, DeviceFilter::Laptop);
        assert_eq!(summary["p_device_label"], "desktop");
        assert_eq!(summary["p_from"], "2026-12-01");
        assert_eq!(summary["p_to"], "2027-01-01");
        assert_eq!(summary["p_tz"], "America/Managua");
        assert_eq!(summary["p_exclude_videos"], false);
        let top = top_params("song", dates, 20, 0, false);
        assert_eq!(top["p_kind"], "song");
        assert_eq!(top["p_limit"], 20);
        assert_eq!(top["p_offset"], 0);
        let by = top_by_device_params("artist", dates, 20, 0, false, Some("desktop"));
        assert_eq!(by["p_device_label"], "desktop");
        let none = Dates { from: "a", to: "b", tz: "UTC" };
        assert!(top_by_device_params("song", none, 20, 0, false, None)["p_device_label"].is_null());
        assert_eq!(canonical_label(DeviceFilter::Phone), Some("phone"));
        assert_eq!(canonical_label(DeviceFilter::Laptop), Some("desktop"));
    }

    #[test]
    fn maps_summary_bounds_and_top() {
        let summary = parse_summary(
            r#"{
                "total_ms": 3600000,
                "plays": 10,
                "unique_songs": 4,
                "unique_artists": 2,
                "unique_albums": 1,
                "by_device": [
                    {"device": "phone", "ms": 2400000, "plays": 6},
                    {"device": "desktop", "ms": 900000, "plays": 3},
                    {"device": "tv", "ms": 300000, "plays": 1}
                ],
                "daily": [{"day": "2026-12-14", "ms": 1200000}]
            }"#,
        )
        .unwrap();
        assert_eq!(summary.total_ms, 3_600_000);
        assert_eq!(summary.unique_songs, 4);
        assert_eq!(minutes(summary.total_ms), 60);
        assert_eq!(minutes(119_999), 1);
        assert_eq!(share(&Summary { total_ms: 900_000, ..summary.clone() }).laptop_pct, 25);
        let share = share(&summary);
        assert_eq!(share.phone_pct, 67);
        assert_eq!(share.laptop_pct, 25);
        assert_eq!(share.tv_pct, 8);
        assert!(!is_empty(&summary));

        let bounds = parse_bounds(r#"{"first_at":"2026-01-02T00:00:00+00:00","last_at":null,"plays":3}"#).unwrap();
        assert_eq!(bounds.plays, 3);
        assert!(bounds.last_at.is_none());
        assert_eq!(bounds.first_at.as_deref(), Some("2026-01-02T00:00:00+00:00"));

        let top = parse_top(
            r#"[{
                "key": "vid",
                "title": "Song",
                "subtitle": "Artist",
                "thumbnail_url": "https://example.test/a.jpg",
                "play_ms": 90000,
                "plays": 2,
                "devices": {"phone": 60000, "desktop": 30000}
            }, {"key": 12}]"#,
        )
        .unwrap();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].thumbnail_url.as_deref(), Some("https://example.test/a.jpg"));
        assert_eq!(top[1].key, "12");
        assert!(parse_summary("[]").is_err());
        assert!(parse_top("{}").is_err());
    }

    #[test]
    fn local_filter_uses_device_buckets_when_the_rpc_is_missing() {
        assert!(missing_device_rpc(r#"{"code":"PGRST202","message":"Could not find the function"}"#));
        assert!(missing_device_rpc(r#"stats_top_by_device 404: {"code":"42883","message":"stats_top_by_device missing"}"#));
        assert!(!missing_device_rpc(r#"{"code":"42883","message":"other function"}"#));
        assert!(!missing_device_rpc("not json"));

        let items = parse_top(
            r#"[
                {"key":"a","title":"A","play_ms":150,"devices":{"phone":100,"cel":20,"desktop":50}},
                {"key":"b","title":"B","play_ms":80,"devices":{"desktop":80,"laptop":10}},
                {"key":"c","title":"C","play_ms":40,"devices":{"tv":40,"celular":15}}
            ]"#,
        )
        .unwrap();
        let phones = filter_top(&items, DeviceFilter::Phone);
        assert_eq!(phones.len(), 1);
        assert_eq!(phones[0].key, "a");
        assert_eq!(phones[0].play_ms, 100);
        let laptops = filter_top(&items, DeviceFilter::Laptop);
        assert_eq!(laptops.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), vec!["b", "a"]);
        assert_eq!(laptops[0].play_ms, 80);
        assert_eq!(laptops[1].play_ms, 50);
        assert_eq!(device_bucket("cel"), None);
        assert_eq!(device_bucket("celular"), None);
        assert_eq!(device_bucket("laptop"), None);
        assert_eq!(device_bucket("Laptop"), None);
        assert_eq!(filter_top(&items, DeviceFilter::All).len(), 3);
        assert!(is_empty(&parse_summary(r#"{"total_ms":0,"unique_songs":0,"by_device":[]}"#).unwrap()));
    }
}
