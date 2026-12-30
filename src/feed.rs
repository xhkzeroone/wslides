//! WallpapersWide.com feeds: the RSS address for a source, the links in a feed, and the address
//! of the picture behind a link.
//!
//! The per-resolution feed (`/rss/{mode}-ds_wallpapers-r-{WxH}-p-{page}`) has pages; when it comes
//! back empty the public feed of the same source is used (`/rss/top_wallpapers.html`,
//! `/rss/nature-desktop-wallpapers.html`: 12 pictures, one page).

use serde::{Deserialize, Serialize};

pub const SITE: &str = "https://wallpaperswide.com";

/// The 27 categories of the site, as it names them.
pub const CATEGORIES: [&str; 27] = [
    "Aero",
    "Animals",
    "Architecture",
    "Army",
    "Artistic",
    "Black and White",
    "Cartoons",
    "Celebrities",
    "City",
    "Computers",
    "Cute",
    "Elements",
    "Food and Drink",
    "Funny",
    "Games",
    "Girls",
    "Holidays",
    "Love",
    "Motors",
    "Movies",
    "Music",
    "Nature",
    "Seasons",
    "Space",
    "Sports",
    "Travel",
    "Vintage",
];

/// Where the pictures come from.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Top,
    Latest,
    Random,
    Category,
    Favorites,
}

impl Mode {
    pub const ALL: [Mode; 5] = [
        Mode::Top,
        Mode::Latest,
        Mode::Random,
        Mode::Category,
        Mode::Favorites,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Mode::Top => "top",
            Mode::Latest => "latest",
            Mode::Random => "random",
            Mode::Category => "category",
            Mode::Favorites => "favorites",
        }
    }

    pub fn parse(s: &str) -> Option<Mode> {
        Mode::ALL
            .into_iter()
            .find(|m| m.key().eq_ignore_ascii_case(s.trim()))
    }
}

/// A source with what it needs: the category or the user name.
#[derive(Clone, Debug, PartialEq)]
pub struct Source<'a> {
    pub mode: Mode,
    pub category: &'a str,
    pub user: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FeedError {
    NoCategory,
    NoUser,
    BadUser,
    BadResolution,
}

/// A byte that may stand in a path segment of the site as it is.
fn safe(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
}

/// "Black and White" → "black_and_white", "Food & Drink" → "food___drink" (the site's own rule:
/// lower case, `&`, `'`, `` ` `` and spaces become `_`). `None` for other characters.
pub fn category_slug(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    name.bytes()
        .map(|b| match b {
            b'&' | b'\'' | b'`' | b' ' => Some('_'),
            b if safe(b) => Some(b.to_ascii_lowercase() as char),
            _ => None,
        })
        .collect()
}

/// "1920x1080" → (1920, 1080).
pub fn parse_resolution(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.trim().split_once(['x', 'X', '×'])?;
    let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

fn mode_part(src: &Source) -> Result<String, FeedError> {
    Ok(match src.mode {
        Mode::Top | Mode::Latest | Mode::Random => src.mode.key().to_string(),
        Mode::Category => format!(
            "category-{}",
            category_slug(src.category).ok_or(FeedError::NoCategory)?
        ),
        Mode::Favorites => {
            let u = src.user.trim();
            if u.is_empty() {
                return Err(FeedError::NoUser);
            }
            if !u.bytes().all(safe) {
                return Err(FeedError::BadUser);
            }
            format!("favorites-{u}")
        }
    })
}

/// The paged feed for one resolution.
pub fn feed_url(src: &Source, resolution: &str, page: u32) -> Result<String, FeedError> {
    let (w, h) = parse_resolution(resolution).ok_or(FeedError::BadResolution)?;
    Ok(format!(
        "{SITE}/rss/{}-ds_wallpapers-r-{w}x{h}-p-{}",
        mode_part(src)?,
        page.max(1)
    ))
}

/// The public feed of the source (one page), `None` for favorites (it has none).
pub fn public_feed_url(src: &Source) -> Option<String> {
    let name = match src.mode {
        Mode::Top => "top_wallpapers".to_string(),
        Mode::Latest => "latest_wallpapers".to_string(),
        Mode::Random => "random_wallpapers".to_string(),
        Mode::Category => format!("{}-desktop-wallpapers", category_slug(src.category)?),
        Mode::Favorites => return None,
    };
    Some(format!("{SITE}/rss/{name}.html"))
}

/// The `<link>` of every `<item>` of a feed, in order.
pub fn links(xml: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find("<item") {
        rest = &rest[i + 5..];
        let end = rest.find("</item>").unwrap_or(rest.len());
        let item = &rest[..end];
        if let Some(l) = tag_text(item, "link") {
            out.push(l);
        }
        rest = &rest[end..];
    }
    out
}

/// The `<title>` of every item, by link (for a readable name).
pub fn titles(xml: &str) -> Vec<(&str, &str)> {
    let mut out = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find("<item") {
        rest = &rest[i + 5..];
        let end = rest.find("</item>").unwrap_or(rest.len());
        let item = &rest[..end];
        if let (Some(l), Some(t)) = (tag_text(item, "link"), tag_text(item, "title")) {
            out.push((l, t));
        }
        rest = &rest[end..];
    }
    out
}

fn tag_text<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let i = s.find(&open)?;
    let after = &s[i + open.len()..];
    // `<link>` and `<link attr…>`, not `<linkfoo>`
    if !after.starts_with(['>', ' ', '\t', '\n', '\r']) {
        return None;
    }
    let body = &after[after.find('>')? + 1..];
    let text = body[..body.find(&close)?].trim();
    let text = text
        .strip_prefix("<![CDATA[")
        .and_then(|t| t.strip_suffix("]]>"))
        .unwrap_or(text)
        .trim();
    (!text.is_empty()).then_some(text)
}

/// `https://wallpaperswide.com/mountain_sunset_2-wallpapers.html` → `mountain_sunset_2`.
pub fn slug(link: &str) -> Option<&str> {
    let link = link.trim();
    let link = link.split(['#', '?']).next()?;
    let (_, file) = link.rsplit_once('/')?;
    let s = file
        .strip_suffix("-wallpapers.html")
        .or_else(|| file.strip_suffix(".html"))?;
    (!s.is_empty() && s.bytes().all(safe)).then_some(s)
}

/// The picture of `slug` at `resolution`.
pub fn download_url(slug: &str, resolution: &str) -> Option<String> {
    let (w, h) = parse_resolution(resolution)?;
    (!slug.is_empty() && slug.bytes().all(safe))
        .then(|| format!("{SITE}/download/{slug}-wallpaper-{w}x{h}.jpg"))
}

/// The page of the picture on the site.
pub fn page_url(slug: &str) -> String {
    format!("{SITE}/{slug}-wallpapers.html")
}

/// "mountain_sunset_2" → "Mountain sunset 2" (when the feed gave no title).
pub fn pretty(slug: &str) -> String {
    let s = slug.replace('_', " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => s,
    }
}

/// FNV-1a 64-bit: the hash kept in `history.bin` for each picture shown (same as WallSlides 0.0.1).
pub const fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?><rss><channel><title>x</title><link>https://wallpaperswide.com</link>
<item><title>Mountain Sunset 2</title><link>https://wallpaperswide.com/mountain_sunset_2-wallpapers.html</link></item>
<item>
	<title>No wallpapers found</title>
</item>
<item><title>B</title><link><![CDATA[ https://wallpaperswide.com/black_cat-wallpapers.html ]]></link></item>
</channel></rss>"#;

    #[test]
    fn category_slugs() {
        assert_eq!(
            category_slug("Black and White").as_deref(),
            Some("black_and_white")
        );
        assert_eq!(
            category_slug("Food & Drink").as_deref(),
            Some("food___drink")
        );
        assert_eq!(category_slug("  "), None);
        assert_eq!(category_slug("a/b"), None);
    }

    #[test]
    fn feed_urls() {
        let s = Source {
            mode: Mode::Category,
            category: "Nature",
            user: "",
        };
        assert_eq!(
            feed_url(&s, "1920x1080", 2).unwrap(),
            "https://wallpaperswide.com/rss/category-nature-ds_wallpapers-r-1920x1080-p-2"
        );
        assert_eq!(
            public_feed_url(&s).unwrap(),
            "https://wallpaperswide.com/rss/nature-desktop-wallpapers.html"
        );
        let top = Source {
            mode: Mode::Top,
            category: "",
            user: "",
        };
        assert_eq!(
            public_feed_url(&top).unwrap(),
            "https://wallpaperswide.com/rss/top_wallpapers.html"
        );
        let fav = Source {
            mode: Mode::Favorites,
            category: "",
            user: " ",
        };
        assert_eq!(feed_url(&fav, "1920x1080", 1), Err(FeedError::NoUser));
        assert_eq!(feed_url(&top, "wide", 1), Err(FeedError::BadResolution));
        assert_eq!(public_feed_url(&fav), None);
    }

    #[test]
    fn parse_feed() {
        let l = links(XML);
        assert_eq!(
            l,
            [
                "https://wallpaperswide.com/mountain_sunset_2-wallpapers.html",
                "https://wallpaperswide.com/black_cat-wallpapers.html"
            ]
        );
        assert_eq!(slug(l[0]), Some("mountain_sunset_2"));
        assert_eq!(titles(XML)[0].1, "Mountain Sunset 2");
        assert_eq!(slug("https://wallpaperswide.com/a b-wallpapers.html"), None);
        assert_eq!(
            download_url("mountain_sunset_2", "2560x1440").unwrap(),
            "https://wallpaperswide.com/download/mountain_sunset_2-wallpaper-2560x1440.jpg"
        );
    }

    #[test]
    fn resolutions_and_hash() {
        assert_eq!(parse_resolution("2560x1440"), Some((2560, 1440)));
        assert_eq!(parse_resolution("0x1"), None);
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(pretty("black_cat"), "Black cat");
    }
}
