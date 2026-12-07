//! «Главное» и «Подкасты и книги» классического интерфейса: блоки `landing3` и каталога подкастов.

use super::landing::{trend, web_target, BlockDef, LBlock, LCard, Skeleton};
use super::target;
use super::types::{album_kind_word, parse_album, parse_artist, parse_playlist, parse_track, str_of, Album};
use crate::fmt::{plural, tracks_word};
use serde_json::Value;

pub const MAIN: &str = "/landing3?blocks=personalplaylists,play-contexts,promotions,podcasts,new-releases,new-playlists,chart,mixes";
pub const BOOKS: &str = "/non-music/catalogue";

/// Сколько строк описания у карточки: у личных плейлистов три, у остальных две.
const PERSONAL_LINES: &str = "3";
const LINES: &str = "2";

fn episodes(n: u64) -> String {
    plural(n, "выпуск", "выпуска", "выпусков")
}

/// «2026 · сингл», у обычных альбомов — год.
pub fn album_line(a: &Album, v: &Value) -> String {
    let year = v.get("year").and_then(Value::as_u64).map(|y| y.to_string()).unwrap_or_default();
    let kind = if a.kind != "single" && a.kind != "compilation" { String::new() } else { album_kind_word(&a.kind).to_lowercase() };
    let version = str_of(v, "version").to_lowercase();
    [year, if kind.is_empty() { version } else { kind }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn album(v: &Value) -> Option<LCard> {
    let a = parse_album(v)?;
    let podcast = a.kind == "podcast" || (a.kind == "audiobook" && a.artists.is_empty());
    let count = v.get("trackCount").and_then(Value::as_u64).unwrap_or(0);
    let about = [str_of(v, "shortDescription"), str_of(v, "description")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    Some(LCard {
        title: a.title.clone(),
        subtitle: if podcast { about } else { a.artists.clone() },
        sub2: if podcast { episodes(count) } else { album_line(&a, v) },
        extra: if podcast { LINES.into() } else { String::new() },
        covers: a.cover.iter().cloned().collect(),
        target: target::album(&a.id),
        kind: a.kind,
        ..Default::default()
    })
}

fn playlist(v: &Value, lines: &str) -> Option<LCard> {
    let p = parse_playlist(v)?;
    let likes = p.kind == "3";
    Some(LCard {
        title: p.title,
        subtitle: if likes { tracks_word(p.track_count) } else { str_of(v, "description") },
        sub2: if likes { String::new() } else { tracks_word(p.track_count) },
        extra: lines.into(),
        covers: p.covers,
        target: if likes { "likes".into() } else { target::playlist(&p.uid, &p.kind) },
        ..Default::default()
    })
}

fn artist(v: &Value) -> Option<LCard> {
    let a = parse_artist(v)?;
    Some(LCard {
        title: a.name,
        subtitle: if a.tracks > 0 { tracks_word(a.tracks) } else { String::new() },
        sub2: super::catalog::genre_names(&a.genres),
        covers: a.cover.into_iter().collect(),
        round: true,
        target: target::artist(&a.id),
        ..Default::default()
    })
}

fn card(entity: &Value) -> Option<LCard> {
    let d = entity.get("data")?;
    match entity.get("type")?.as_str()? {
        "personal-playlist" => {
            let p = d.get("data")?;
            let mut c = playlist(p, PERSONAL_LINES)?;
            // Новый плейлист отмечен точкой.
            c.pos = (p.get("everPlayed").and_then(Value::as_bool) == Some(false)) as u32;
            Some(c)
        }
        "play-context" => {
            let p = d.get("payload")?;
            match d.get("context")?.as_str()? {
                "album" => album(p),
                "artist" => artist(p),
                "playlist" => playlist(p, LINES),
                _ => None,
            }
        }
        "promotion" => Some(LCard {
            title: str_of(d, "title"),
            subtitle: str_of(d, "subtitle"),
            extra: str_of(d, "heading").to_uppercase(),
            covers: vec![str_of(d, "image")],
            target: web_target(&str_of(d, "url")),
            ..Default::default()
        }),
        "podcast" => {
            let mut c = album(d.get("podcast")?)?;
            let about = str_of(d, "description");
            if !about.is_empty() {
                c.subtitle = about;
            }
            Some(c)
        }
        "album" => album(d),
        "playlist" => playlist(d, LINES),
        "album-chart-item" => {
            let mut c = album(d.get("album")?)?;
            let pos = d.pointer("/chartPosition/position").and_then(Value::as_u64).unwrap_or(0);
            c.title = format!("{pos} {}", c.title);
            Some(c)
        }
        "mix-link" | "mix" => Some(LCard {
            title: str_of(d, "title"),
            covers: vec![[str_of(d, "backgroundImageUri"), str_of(d, "coverWhite"), str_of(d, "coverUri")].into_iter().find(|s| !s.is_empty())?],
            target: web_target(&str_of(d, "url")),
            ..Default::default()
        }),
        _ => None,
    }
}

fn block(v: &Value) -> Option<(BlockDef, LBlock)> {
    let empty = Vec::new();
    let entities = v.get("entities").and_then(Value::as_array).unwrap_or(&empty);
    let kind = match v.get("type")?.as_str()? {
        "personal-playlists" => "PERSONAL_PLAYLISTS",
        "play-contexts" | "podcasts" | "new-releases" | "new-playlists" | "editorial-playlists" | "album-chart" | "recently-played" => "CARDS",
        "promotions" => "EDITORIAL_PROMOTIONS",
        "chart" => "CHART_TRACKS",
        "mixes" => "CLASSIC_MIXES",
        _ => return None,
    };
    let mut b = LBlock::default();
    if kind == "CHART_TRACKS" {
        for e in entities {
            let Some(t) = e.pointer("/data/track").and_then(parse_track) else { continue };
            let pos = e.pointer("/data/chart/position").and_then(Value::as_u64).unwrap_or(0) as u32;
            let progress = e.pointer("/data/chart/progress").and_then(Value::as_str).unwrap_or("same");
            b.tracks.push(t);
            b.chart.push((pos, trend(progress)));
        }
    } else {
        b.cards = entities.iter().filter_map(card).collect();
    }
    let def = BlockDef {
        id: format!("classic-{}", str_of(v, "id")),
        kind: kind.into(),
        title: str_of(v, "title").trim().into(),
        desc: str_of(v, "description"),
        uri: None,
        more: !matches!(kind, "PERSONAL_PLAYLISTS" | "EDITORIAL_PROMOTIONS"),
        more_target: None,
        text: String::new(),
        lines: 0,
    };
    Some((def, b))
}

pub fn parse(v: &Value) -> Skeleton {
    let mut sk = Skeleton::default();
    for (def, b) in v.get("blocks").and_then(Value::as_array).into_iter().flatten().filter_map(block) {
        sk.inline.insert(def.id.clone(), b);
        sk.head.push(def);
    }
    sk
}
