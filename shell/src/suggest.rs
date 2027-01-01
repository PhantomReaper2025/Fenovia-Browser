//! Ranking of address suggestions from the bookmarks and history that
//! `Persisted` already holds. Pure: no file, clock, network or global state.
//! The omnibox controller keeps results and keyboard selection local.

use std::collections::HashMap;

use url::Url;

/// One suggested page. `url` is the stored URL, unchanged; the caller
/// navigates through the usual policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub title: String,
    pub url: String,
    pub bookmarked: bool,
}

/// Local omnibox UI state. No network requests are made and a navigation
/// is selected only by the user's explicit keyboard or mouse action.
#[derive(Clone, Debug, Default)]
pub struct OmniboxSuggestions {
    query: String,
    items: Vec<Suggestion>,
    selected: Option<usize>,
}

impl OmniboxSuggestions {
    pub fn refresh(
        &mut self,
        query: &str,
        bookmarks: &[(String, String)],
        history: &[(String, String, String)],
        limit: usize,
    ) {
        if self.query == query {
            return;
        }
        self.query = query.to_owned();
        self.items = suggest(query, bookmarks, history, limit);
        self.selected = None;
    }

    pub fn items(&self) -> &[Suggestion] {
        &self.items
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected_url(&self) -> Option<&str> {
        self.selected
            .and_then(|index| self.items.get(index))
            .map(|item| item.url.as_str())
    }

    /// Up/Down cycle through suggestions without altering the typed query.
    pub fn cycle(&mut self, direction: i32) {
        if self.items.is_empty() || direction == 0 {
            return;
        }
        let count = self.items.len() as i32;
        let current = self.selected.map(|i| i as i32);
        self.selected = Some(match current {
            Some(i) => (i + direction.signum()).rem_euclid(count) as usize,
            None if direction < 0 => self.items.len() - 1,
            None => 0,
        });
    }

    /// Escape hides these results until the user changes the query.
    pub fn dismiss(&mut self) {
        self.items.clear();
        self.selected = None;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// How well a page matches. The order of the variants is the ranking order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// The URL text starts with it.
    UrlPrefix,
    /// The title starts with it.
    TitlePrefix,
    /// A word in the title or a host label starts with it.
    WordStart,
    /// It is somewhere in the title or the URL text.
    Anywhere,
}

/// Everything known about one URL.
struct Page<'a> {
    url: &'a str,
    host: String,
    /// Host without `www.`, port, path, query and fragment, in lower case.
    /// User name and password are never part of it.
    text: String,
    bookmark: Option<(usize, &'a str)>,
    /// Position of the newest visit; history is newest first.
    visited: Option<usize>,
    newest_title: Option<&'a str>,
    /// Every title of this URL, in lower case.
    titles: Vec<String>,
}

/// `bookmarks` and `history` are the lists of `Persisted`; history is newest
/// first. At most `limit` pages, the best first.
pub fn suggest(
    query: &str,
    bookmarks: &[(String, String)],
    history: &[(String, String, String)],
    limit: usize,
) -> Vec<Suggestion> {
    let query = query.trim().to_lowercase();
    let rest = query
        .strip_prefix("http://")
        .or_else(|| query.strip_prefix("https://"))
        .unwrap_or(&query);
    let rest = rest.strip_prefix("www.").unwrap_or(rest).trim();
    if rest.is_empty() || limit == 0 {
        return Vec::new();
    }
    let words: Vec<&str> = rest.split_whitespace().collect();

    let mut pages: Vec<Page> = Vec::new();
    let mut seen: HashMap<Url, usize> = HashMap::new();
    for (position, (title, url)) in bookmarks.iter().enumerate() {
        if let Some(page) = page_for(&mut pages, &mut seen, url) {
            if page.bookmark.is_none() {
                page.bookmark = Some((position, title));
                page.url = url;
            }
            page.titles.push(title.to_lowercase());
        }
    }
    for (position, (title, url, _time)) in history.iter().enumerate() {
        if let Some(page) = page_for(&mut pages, &mut seen, url) {
            if page.visited.is_none() {
                page.visited = Some(position);
                if page.bookmark.is_none() {
                    page.url = url;
                }
            }
            if page.newest_title.is_none() && !title.trim().is_empty() {
                page.newest_title = Some(title);
            }
            page.titles.push(title.to_lowercase());
        }
    }

    let mut found: Vec<(Class, bool, usize, usize, &Page)> = pages
        .iter()
        .filter_map(|page| {
            let class = page
                .titles
                .iter()
                .filter_map(|title| class_of(page, title, rest, &words))
                .min()?;
            Some((
                class,
                page.bookmark.is_none(),
                page.visited.unwrap_or(usize::MAX),
                page.bookmark.map_or(usize::MAX, |(position, _)| position),
                page,
            ))
        })
        .collect();
    found.sort_by_key(|f| (f.0, f.1, f.2, f.3));
    found
        .into_iter()
        .take(limit)
        .map(|(.., page)| Suggestion {
            title: page
                .bookmark
                .map(|(_, title)| title)
                .filter(|title| !title.trim().is_empty())
                .or(page.newest_title)
                .unwrap_or(&page.host)
                .to_string(),
            url: page.url.to_string(),
            bookmarked: page.bookmark.is_some(),
        })
        .collect()
}

/// The page of a stored URL, made on first sight. `None` for anything that is
/// not a web page with a host.
fn page_for<'p, 'a>(
    pages: &'p mut Vec<Page<'a>>,
    seen: &mut HashMap<Url, usize>,
    stored: &'a str,
) -> Option<&'p mut Page<'a>> {
    let parsed = Url::parse(stored).ok()?;
    // Do not resurrect or display embedded credentials in a popup.
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let host = parsed.host_str().filter(|h| !h.is_empty())?.to_string();
    let index = match seen.get(&parsed) {
        Some(&index) => index,
        None => {
            let mut text = host.strip_prefix("www.").unwrap_or(&host).to_string();
            if let Some(port) = parsed.port() {
                text.push_str(&format!(":{port}"));
            }
            text.push_str(parsed.path());
            if let Some(q) = parsed.query() {
                text.push('?');
                text.push_str(q);
            }
            if let Some(f) = parsed.fragment() {
                text.push('#');
                text.push_str(f);
            }
            pages.push(Page {
                url: stored,
                host,
                text: text.to_lowercase(),
                bookmark: None,
                visited: None,
                newest_title: None,
                titles: Vec::new(),
            });
            seen.insert(parsed, pages.len() - 1);
            pages.len() - 1
        }
    };
    pages.get_mut(index)
}

/// The best class of the whole query, or else the worst among its words.
/// `None` when a word is neither in the title nor in the URL text.
fn class_of(page: &Page, title: &str, whole: &str, words: &[&str]) -> Option<Class> {
    if let Some(class) = match_one(page, title, whole) {
        return Some(class);
    }
    let mut worst = Class::UrlPrefix;
    for word in words {
        worst = worst.max(match_one(page, title, word)?);
    }
    Some(worst)
}

fn match_one(page: &Page, title: &str, needle: &str) -> Option<Class> {
    if page.text.starts_with(needle) {
        return Some(Class::UrlPrefix);
    }
    if title.starts_with(needle) {
        return Some(Class::TitlePrefix);
    }
    let host = page.host.strip_prefix("www.").unwrap_or(&page.host);
    if starts_a_word(title, needle) || host.split('.').any(|label| label.starts_with(needle)) {
        return Some(Class::WordStart);
    }
    if title.contains(needle) || page.text.contains(needle) {
        return Some(Class::Anywhere);
    }
    None
}

/// A word starts after a character that is not a letter or digit.
fn starts_a_word(text: &str, needle: &str) -> bool {
    let mut after_letter_or_digit = false;
    text.char_indices().any(|(i, c)| {
        let hit = !after_letter_or_digit && text[i..].starts_with(needle);
        after_letter_or_digit = c.is_alphanumeric();
        hit
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(t, u)| (t.to_string(), u.to_string()))
            .collect()
    }

    fn visits(list: &[(&str, &str)]) -> Vec<(String, String, String)> {
        list.iter()
            .map(|(t, u)| (t.to_string(), u.to_string(), "12:00".to_string()))
            .collect()
    }

    fn urls(found: &[Suggestion]) -> Vec<&str> {
        found.iter().map(|s| s.url.as_str()).collect()
    }

    #[test]
    fn omnibox_selection_is_explicit_and_cycles() {
        let bookmarks = vec![
            ("Alpha".to_owned(), "https://alpha.example/".to_owned()),
            ("Alpine".to_owned(), "https://alpine.example/".to_owned()),
        ];
        let mut state = OmniboxSuggestions::default();
        state.refresh("al", &bookmarks, &[], 8);
        assert_eq!(state.items().len(), 2);
        assert_eq!(state.selected_url(), None);
        state.cycle(1);
        assert_eq!(state.selected_url(), Some("https://alpha.example/"));
        state.cycle(1);
        assert_eq!(state.selected_url(), Some("https://alpine.example/"));
        state.cycle(1);
        assert_eq!(state.selected_url(), Some("https://alpha.example/"));
        state.cycle(-1);
        assert_eq!(state.selected_url(), Some("https://alpine.example/"));
        state.refresh("alp", &bookmarks, &[], 8);
        assert_eq!(state.selected_url(), None);
        state.cycle(-1);
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn omnibox_escape_stays_dismissed_until_query_changes() {
        let bookmarks = vec![("Alpha".to_owned(), "https://alpha.example/".to_owned())];
        let mut state = OmniboxSuggestions::default();
        state.refresh("a", &bookmarks, &[], 8);
        state.dismiss();
        state.refresh("a", &bookmarks, &[], 8);
        assert!(state.items().is_empty());
        state.refresh("al", &bookmarks, &[], 8);
        assert_eq!(state.items().len(), 1);
        state.clear();
        state.refresh("al", &bookmarks, &[], 8);
        assert_eq!(state.items().len(), 1);
    }

    #[test]
    fn prefix_of_host_beats_title_and_substring() {
        let history = visits(&[
            ("About", "https://other.test/myrust"),
            ("The rust book", "https://book.test/"),
            ("Rust weekly", "https://weekly.test/"),
            ("x", "https://rust-lang.org/"),
        ]);
        assert_eq!(
            urls(&suggest("rust", &[], &history, 10)),
            [
                "https://rust-lang.org/",
                "https://weekly.test/",
                "https://book.test/",
                "https://other.test/myrust",
            ]
        );
    }

    #[test]
    fn www_and_scheme_do_not_matter() {
        let history = visits(&[("Home", "https://www.Example.com/Docs")]);
        for q in [
            "example",
            "www.example",
            "http://example",
            "https://www.example.com/docs",
            "  EXAMPLE.COM/do  ",
        ] {
            assert_eq!(
                urls(&suggest(q, &[], &history, 5)),
                ["https://www.Example.com/Docs"],
                "{q}"
            );
        }
        assert!(suggest("https://www.", &[], &history, 5).is_empty());
    }

    #[test]
    fn word_start_beats_inner_match() {
        let history = visits(&[
            ("unbroken", "https://a.test/"),
            ("a (broken) thing", "https://b.test/"),
            ("x", "https://c.broker.test/"),
        ]);
        assert_eq!(
            urls(&suggest("bro", &[], &history, 10)),
            [
                "https://b.test/",
                "https://c.broker.test/",
                "https://a.test/"
            ]
        );
    }

    #[test]
    fn bookmark_goes_first_within_a_class_only() {
        let bookmarks = marks(&[
            ("Old news", "https://z.test/"),
            ("inside xnews", "https://y.test/"),
        ]);
        let history = visits(&[
            ("Daily news", "https://a.test/"),
            ("x", "https://news.test/"),
        ]);
        let found = suggest("news", &bookmarks, &history, 10);
        assert_eq!(
            urls(&found),
            [
                "https://news.test/",
                "https://z.test/",
                "https://a.test/",
                "https://y.test/",
            ]
        );
        assert!(found[1].bookmarked && !found[2].bookmarked);
    }

    #[test]
    fn recent_goes_first() {
        let history = visits(&[("Page", "https://two.test/"), ("Page", "https://one.test/")]);
        assert_eq!(
            urls(&suggest("page", &[], &history, 10)),
            ["https://two.test/", "https://one.test/"]
        );
        let bookmarks = marks(&[
            ("Page", "https://never.test/"),
            ("Page", "https://one.test/"),
        ]);
        assert_eq!(
            urls(&suggest("page", &bookmarks, &history, 10))[..2],
            ["https://one.test/", "https://never.test/"]
        );
    }

    #[test]
    fn never_visited_bookmarks_keep_their_order() {
        let bookmarks = marks(&[
            ("Kit c", "https://c.test/"),
            ("Kit a", "https://a.test/"),
            ("Kit b", "https://b.test/"),
        ]);
        assert_eq!(
            urls(&suggest("kit", &bookmarks, &[], 10)),
            ["https://c.test/", "https://a.test/", "https://b.test/"]
        );
    }

    #[test]
    fn every_word_must_match() {
        let history = visits(&[("Rust book", "https://doc.test/stable")]);
        assert_eq!(suggest("book stable", &[], &history, 5).len(), 1);
        assert!(suggest("book nightly", &[], &history, 5).is_empty());
        // Whole query first; else the worst word: "ook" is only inside.
        let history = visits(&[
            ("ook and doc", "https://a.test/"),
            ("doc words book", "https://b.test/"),
        ]);
        assert_eq!(
            urls(&suggest("book doc", &[], &history, 5)),
            ["https://b.test/"]
        );
        let history = visits(&[
            ("facts alpha", "https://a.test/"),
            ("alpha acts", "https://b.test/"),
        ]);
        assert_eq!(
            urls(&suggest("acts alpha", &[], &history, 5)),
            ["https://b.test/", "https://a.test/"]
        );
    }

    #[test]
    fn one_entry_per_url_with_the_bookmark_title() {
        let bookmarks = marks(&[("Mine", "https://site.test")]);
        let history = visits(&[
            ("", "https://site.test/"),
            ("Newest words", "https://SITE.test/"),
            ("Older words", "https://site.test/"),
            ("", "https://bare.test/"),
            ("", "https://two.test/"),
            ("Second", "https://two.test/"),
        ]);
        for q in ["site", "mine", "newest", "older"] {
            let found = suggest(q, &bookmarks, &history, 10);
            assert_eq!(
                found,
                [Suggestion {
                    title: "Mine".into(),
                    url: "https://site.test".into(),
                    bookmarked: true,
                }],
                "{q}"
            );
        }
        assert_eq!(suggest("bare", &[], &history, 10)[0].title, "bare.test");
        assert_eq!(suggest("two", &[], &history, 10)[0].title, "Second");
        assert_eq!(suggest("older", &[], &history, 10)[0].title, "Newest words");
    }

    #[test]
    fn limit_is_applied_after_ordering() {
        let history = visits(&[
            ("a shop", "https://one.test/"),
            ("x", "https://two.test/inshop"),
            ("x", "https://shop.test/"),
        ]);
        assert_eq!(
            urls(&suggest("shop", &[], &history, 1)),
            ["https://shop.test/"]
        );
        assert_eq!(suggest("shop", &[], &history, 2).len(), 2);
        assert_eq!(suggest("shop", &[], &history, usize::MAX).len(), 3);
    }

    #[test]
    fn empty_query_empty_lists_and_zero_limit() {
        let history = visits(&[("A", "https://a.test/")]);
        for q in ["", "   ", "http://", "www."] {
            assert!(suggest(q, &[], &history, 8).is_empty(), "{q:?}");
        }
        assert!(suggest("a", &[], &[], 8).is_empty());
        assert!(suggest("a", &[], &history, 0).is_empty());
    }

    #[test]
    fn non_web_and_broken_urls_are_skipped() {
        let list = [
            ("match", "fenovia://history"),
            ("match", "file:///etc/match"),
            ("match", "data:text/html,match"),
            ("match", "javascript:match()"),
            ("match", "not a url match"),
            ("match", "http://"),
            ("match", "http://[::bad/"),
            ("match", ""),
            ("match", "http://ok.test/"),
        ];
        assert_eq!(
            urls(&suggest("match", &marks(&list), &visits(&list), 20)),
            ["http://ok.test/"]
        );
    }

    #[test]
    fn credential_bearing_urls_are_never_suggested() {
        let history = visits(&[("Box", "https://alice:hunter2@box.test:8443/in?a=1#top")]);
        for q in [
            "alice",
            "hunter2",
            "hunter",
            "@box",
            "box",
            "box.test:8443/in",
            "a=1",
            "#top",
        ] {
            assert!(suggest(q, &[], &history, 8).is_empty(), "{q}");
        }
        let untitled = visits(&[("", "https://alice@box.test/")]);
        assert!(suggest("box", &[], &untitled, 8).is_empty());
    }

    #[test]
    fn unicode_titles_and_odd_queries_do_not_panic() {
        let history = visits(&[
            ("Über Öfen", "https://ofen.test/"),
            ("İstanbul 🚀 100%", "https://i.test/a%20b"),
            ("back\\slash", "https://s.test/"),
        ]);
        assert_eq!(suggest("über öf", &[], &history, 8).len(), 1);
        assert_eq!(suggest("ÖFEN", &[], &history, 8).len(), 1);
        assert_eq!(suggest("İst", &[], &history, 8).len(), 1);
        assert_eq!(suggest("🚀", &[], &history, 8).len(), 1);
        assert_eq!(suggest("%", &[], &history, 8).len(), 1);
        assert_eq!(suggest("\\", &[], &history, 8).len(), 1);
        for q in ["İ", "\u{307}", "((", "*.?[", "\0", "\u{2003}x\u{2003}y"] {
            suggest(q, &[], &history, 8);
        }
        assert!(suggest(&"long ".repeat(20_000), &[], &history, 8).is_empty());
        assert!(suggest(&"x".repeat(100_000), &[], &history, 8).is_empty());
    }

    #[test]
    fn full_history_is_fast_and_deterministic() {
        let history: Vec<_> = (0..200)
            .map(|i| {
                (
                    format!("Page {i}"),
                    format!("https://h{i}.test/p"),
                    "09:00".to_string(),
                )
            })
            .collect();
        let bookmarks: Vec<_> = (0..1000)
            .map(|i| (format!("Mark {i}"), format!("https://b{i}.test/p")))
            .collect();
        let first = suggest("test", &bookmarks, &history, 2000);
        assert_eq!(first.len(), 1200);
        assert_eq!(first, suggest("test", &bookmarks, &history, 2000));
    }
}
