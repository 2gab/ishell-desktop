// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of `config.toml`: reading what this version uses, and changing one value
//! without touching anything else, comments included.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use ishell_proto::config::{
    GLYPHS, LYRICS_STYLES, MAX_NICK_CHARS, MAX_VIZ_FPS, MIN_VIZ_FPS, PLAYER_WALLPAPER, THEMES,
    VIZ_FPS, VIZ_STYLES, WALLPAPER, WALLPAPERS, in_place_of_image,
};
use ishell_proto::event::ConfigEntry;
use toml::de::{DeTable, DeValue};
use toml::{Table, Value};
use toml_edit::{self as edit, Decor, DocumentMut, InlineTable, Item, Key, RawString};

/// What this version reads, with its defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    pub theme: String,
    /// Of `[desktop]`, which Android keeps and doesn't use.
    pub glyphs: String,
    /// The style of the visualizer, or `off`.
    pub viz: String,
    /// Of `[desktop]`: how many frames of it a second has at most.
    pub viz_fps: u8,
    /// Behind every mode but the player, which has its own.
    pub wallpaper: String,
    pub player_wallpaper: String,
    /// Whether the visualizer goes over the wallpaper of the player.
    pub player_cava: bool,
    /// How the current line of the lyrics is drawn.
    pub lyrics_style: String,
    /// Whether the changes to a playlist become a commit by themselves.
    pub autosave: bool,
    /// After how many seconds with no other change.
    pub autosave_interval: u8,
    /// Whether what plays is recorded.
    pub history: bool,
    /// The name in the modeline. Empty, there is none.
    pub nick: String,
    /// Of `[desktop]`: whether the media keys, through the D-Bus of the session, reach the player.
    pub mpris: bool,
}

/// The keys that change something here, in the order that they are shown.
pub const USED: [(&str, &str); 13] = [
    ("look", "theme"),
    ("look", "viz"),
    ("look", "wallpaper"),
    ("look", "player_wallpaper"),
    ("look", "player_cava"),
    ("look", "lyrics_style"),
    ("playlist", "autosave"),
    ("playlist", "autosave_interval"),
    ("history", "history"),
    ("profile", "nick"),
    ("desktop", "glyphs"),
    ("desktop", "viz_fps"),
    ("desktop", "mpris"),
];

impl Default for Values {
    fn default() -> Self {
        Self {
            theme: THEMES[0].to_owned(),
            glyphs: GLYPHS[0].to_owned(),
            viz: VIZ_STYLES[0].to_owned(),
            viz_fps: VIZ_FPS,
            wallpaper: WALLPAPER.to_owned(),
            player_wallpaper: PLAYER_WALLPAPER.to_owned(),
            player_cava: false,
            lyrics_style: LYRICS_STYLES[0].to_owned(),
            autosave: true,
            autosave_interval: 30,
            history: true,
            nick: String::new(),
            mpris: true,
        }
    }
}

impl Values {
    /// The value of a key in [`USED`], as `:set` writes it.
    pub fn get(&self, key: &str) -> Option<String> {
        Some(match key {
            "theme" => self.theme.clone(),
            "glyphs" => self.glyphs.clone(),
            "viz" => self.viz.clone(),
            "viz_fps" => self.viz_fps.to_string(),
            "wallpaper" => self.wallpaper.clone(),
            "player_wallpaper" => self.player_wallpaper.clone(),
            "player_cava" => on_or_off(self.player_cava),
            "lyrics_style" => self.lyrics_style.clone(),
            "autosave" => on_or_off(self.autosave),
            "autosave_interval" => self.autosave_interval.to_string(),
            "history" => on_or_off(self.history),
            "nick" => self.nick.clone(),
            "mpris" => on_or_off(self.mpris),
            _ => return None,
        })
    }

    /// The keys that have `image`, and what is drawn in the place of each.
    fn images(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let keys = [
            ("wallpaper", &self.wallpaper),
            ("player_wallpaper", &self.player_wallpaper),
        ];
        let images = keys.into_iter().filter(|(_, value)| *value == "image");
        // Without the visualizer there are no bars, and the mountains take their place.
        images.map(|(key, _)| match in_place_of_image(key) {
            "cava" if self.viz == "off" => (key, "mountains"),
            drawn => (key, drawn),
        })
    }

    /// What to say of them all at once, if there is any.
    pub fn about_images(&self) -> Option<String> {
        let mut drawn: Vec<_> = self.images().map(|(_, drawn)| drawn).collect();
        drawn.dedup();
        (!drawn.is_empty()).then(|| no_image(&drawn.join(" e ")))
    }
}

/// What is said of `image`, which this version doesn't draw.
fn no_image(drawn: &str) -> String {
    format!("image ainda não existe no desktop; usando {drawn}")
}

fn on_or_off(on: bool) -> String {
    if on { "on" } else { "off" }.to_owned()
}

/// What goes in the file for a value that was typed, if the key takes it.
pub fn typed(key: &str, value: &str) -> Option<Value> {
    let one_of = |options: &[&str]| {
        let known = options.contains(&value);
        known.then(|| Value::String(value.to_owned()))
    };
    let toggle = || match value {
        "on" | "true" => Some(Value::Boolean(true)),
        "off" | "false" => Some(Value::Boolean(false)),
        _ => None,
    };
    match key {
        "theme" => one_of(&THEMES),
        "glyphs" => one_of(&GLYPHS),
        "viz" => one_of(&VIZ_STYLES),
        "wallpaper" | "player_wallpaper" => one_of(&WALLPAPERS),
        "lyrics_style" => one_of(&LYRICS_STYLES),
        "player_cava" | "autosave" | "history" | "mpris" => toggle(),
        "autosave_interval" => {
            let seconds = value.strip_suffix('s').unwrap_or(value).parse();
            let seconds = seconds.ok().and_then(interval)?;
            Some(Value::Integer(seconds.into()))
        }
        "viz_fps" => {
            let frames = value.parse().ok().and_then(fps)?;
            Some(Value::Integer(frames.into()))
        }
        "nick" => nick(value).map(Value::String),
        _ => None,
    }
}

/// A single word, as on Android, or nothing.
fn nick(text: &str) -> Option<String> {
    let nick = text.trim();
    let is_one = !nick.contains(|c: char| c.is_whitespace() || c.is_control());
    (is_one && nick.chars().count() <= MAX_NICK_CHARS).then(|| nick.to_owned())
}

/// Something wrong in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Empty for what is in none.
    pub section: String,
    /// Empty when it is of the whole section.
    pub key: String,
    pub text: String,
}

impl Problem {
    fn new(section: &str, key: &str, text: String) -> Self {
        Self {
            section: section.to_owned(),
            key: key.to_owned(),
            text,
        }
    }

    fn invalid(section: &str, key: &str, used: impl std::fmt::Display) -> Self {
        let text = format!("{section}.{key} inválido, usando {used}");
        Self::new(section, key, text)
    }
}

/// From 10 to 120, in steps of 10, as the stepper of ishell-android.
pub fn interval(seconds: i64) -> Option<u8> {
    let valid = (10..=120).contains(&seconds) && seconds % 10 == 0;
    u8::try_from(seconds).ok().filter(|_| valid)
}

pub fn fps(frames: i64) -> Option<u8> {
    let frames = u8::try_from(frames).ok()?;
    (MIN_VIZ_FPS..=MAX_VIZ_FPS)
        .contains(&frames)
        .then_some(frames)
}

/// The values, and what to tell about the ones that are not valid and got their default, and
/// about what is not read at all.
pub fn read(text: &str) -> Result<(Values, Vec<Problem>), String> {
    let document = parse(text)?;
    let mut warnings = Vec::new();
    let mut choice = |section: &str, key: &str, options: &[&str], default: &str| {
        let found = document.get(section).and_then(|section| section.get(key));
        match found {
            None => {}
            Some(Value::String(value)) if options.contains(&value.as_str()) => {
                return value.clone();
            }
            Some(_) => {
                warnings.push(Problem::invalid(section, key, default));
            }
        }
        default.to_owned()
    };
    let mut values = Values {
        theme: choice("look", "theme", &THEMES, THEMES[0]),
        glyphs: choice("desktop", "glyphs", &GLYPHS, GLYPHS[0]),
        viz: choice("look", "viz", &VIZ_STYLES, VIZ_STYLES[0]),
        wallpaper: choice("look", "wallpaper", &WALLPAPERS, WALLPAPER),
        player_wallpaper: choice("look", "player_wallpaper", &WALLPAPERS, PLAYER_WALLPAPER),
        lyrics_style: choice("look", "lyrics_style", &LYRICS_STYLES, LYRICS_STYLES[0]),
        ..Values::default()
    };
    let find = |section, key| document.get(section).and_then(|table| table.get(key));
    for (section, key, value) in [
        ("playlist", "autosave", &mut values.autosave),
        ("history", "history", &mut values.history),
        ("look", "player_cava", &mut values.player_cava),
        ("desktop", "mpris", &mut values.mpris),
    ] {
        if let Some(found) = find(section, key) {
            match found.as_bool() {
                Some(on) => *value = on,
                None => warnings.push(Problem::invalid(section, key, value)),
            }
        }
    }
    // As on Android, the current name wins when the file has both.
    let mut names = ["autosave_interval", OLD_INTERVAL].into_iter();
    if let Some((name, found)) = names.find_map(|name| Some((name, find("playlist", name)?))) {
        match found.as_integer().and_then(interval) {
            Some(seconds) => values.autosave_interval = seconds,
            None => warnings.push(Problem::invalid("playlist", name, 30)),
        }
    }
    if let Some(found) = find("desktop", "viz_fps") {
        match found.as_integer().and_then(fps) {
            Some(frames) => values.viz_fps = frames,
            None => warnings.push(Problem::invalid("desktop", "viz_fps", VIZ_FPS)),
        }
    }
    if let Some(found) = find("profile", "nick") {
        match found.as_str().and_then(nick) {
            Some(nick) => values.nick = nick,
            None => warnings.push(Problem::invalid("profile", "nick", "nenhum")),
        }
    }
    for (key, drawn) in values.images() {
        let text = format!("look.{key} {}", no_image(drawn));
        warnings.push(Problem::new("look", key, text));
    }
    warnings.extend(ignored(&document));
    Ok((values, warnings))
}

/// The name of `autosave_interval` in the first versions of ishell-android, which still reads it.
const OLD_INTERVAL: &str = "intervalo";

/// Every key of the format, by its section: the ones of ishell-android are right even if this
/// version doesn't read them yet.
const KNOWN: [(&str, &[&str]); 6] = [
    (
        "look",
        &[
            "theme",
            "viz",
            "density",
            "cover",
            "wallpaper",
            "player_wallpaper",
            "player_cava",
            "wallpaper_dim",
            "lyrics_style",
            "font",
            "panes",
            "fullscreen",
        ],
    ),
    ("playlist", &["autosave", "autosave_interval"]),
    ("history", &["history"]),
    ("lock", &["lock_on_screen_off"]),
    ("profile", &["nick"]),
    ("desktop", &["glyphs", "viz_fps", "mpris"]),
];

/// What the file has and nobody reads: a key of another section, or one that doesn't exist. And
/// the old name of a key, which is read.
fn ignored(document: &Table) -> Vec<Problem> {
    let section_of = |key: &str| {
        let mut sections = KNOWN.iter();
        sections.find_map(|(section, keys)| keys.contains(&key).then_some(*section))
    };
    let mut ignored = Vec::new();
    for (name, value) in document {
        let known = KNOWN.iter().find(|(section, _)| section == name);
        // A key may have anything in quotes, and this goes in one line.
        let shown = name.escape_debug();
        match (known, value.as_table()) {
            (Some((_, keys)), Some(table)) => {
                for key in table.keys().filter(|key| !keys.contains(&key.as_str())) {
                    if name == "playlist" && key == OLD_INTERVAL {
                        let text = format!("{key} é o nome antigo; use autosave_interval");
                        ignored.push(Problem::new(name, key, text));
                        continue;
                    }
                    let place = format!("{} em [{name}] é ignorado", key.escape_debug());
                    let text = match section_of(key) {
                        Some(section) => format!("{place}; use [{section}]"),
                        None => format!("{place}; chave desconhecida"),
                    };
                    ignored.push(Problem::new(name, key, text));
                }
            }
            (Some(_), None) => {
                let text = format!("{shown} é ignorado; use [{name}]");
                ignored.push(Problem::new("", name, text));
            }
            (None, Some(_)) => {
                let text = format!("[{shown}] é ignorada; seção desconhecida");
                ignored.push(Problem::new(name, "", text));
            }
            (None, None) if name == "schema_version" => {}
            (None, None) => {
                let text = match section_of(name) {
                    Some(section) => format!("{shown} fora de seção é ignorado; use [{section}]"),
                    None => format!("{shown} fora de seção é ignorado; chave desconhecida"),
                };
                ignored.push(Problem::new("", name, text));
            }
        }
    }
    ignored
}

/// Every key to show: the ones of this version, in the file or not, and then what else the file
/// has. `values` and `problems` are what [`read`] says of the same text.
pub fn entries(text: &str, values: &Values, problems: &[Problem]) -> Vec<ConfigEntry> {
    let Ok(document) = DeTable::parse(text) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (name, value) in document.get_ref() {
        let name = name.get_ref().as_ref();
        if let Some(table) = value.get_ref().as_table() {
            let keys = table.iter().map(|(key, value)| (name, key, value));
            found.extend(keys);
        } else if name != "schema_version" {
            found.extend(
                document
                    .get_ref()
                    .get_key_value(name)
                    .map(|(key, value)| ("", key, value)),
            );
        }
    }
    let entry = |section: &str, key: &str, value: String, line| {
        let is_it = |problem: &&Problem| {
            problem.section == section && (problem.key == key || problem.key.is_empty())
        };
        ConfigEntry {
            section: section.to_owned(),
            key: key.to_owned(),
            value,
            line,
            used: USED.contains(&(section, key)),
            warning: problems.iter().find(is_it).map(|p| p.text.clone()),
        }
    };
    let mut entries = Vec::new();
    for (section, key) in USED {
        let mut found = found.iter();
        let place = found.find(|(of, name, _)| *of == section && name.get_ref() == key);
        let line = place.map(|(_, key, _)| line_of(text, key.span().start));
        entries.push(entry(
            section,
            key,
            values.get(key).unwrap_or_default(),
            line,
        ));
    }
    for (section, key, value) in found {
        let name = key.get_ref().as_ref();
        if USED.contains(&(section, name)) {
            continue;
        }
        let shown = match value.get_ref() {
            DeValue::String(text) => text.to_string(),
            DeValue::Boolean(on) => on_or_off(*on),
            _ => text[value.span()].split_whitespace().collect(),
        };
        let line = Some(line_of(text, key.span().start));
        entries.push(entry(section, name, shown, line));
    }
    // By section, and within each first what is of this version, in the order above.
    let rank = |entry: &ConfigEntry| {
        let known = KNOWN.iter().position(|(name, _)| *name == entry.section);
        let after = known.is_none().then_some(entry.line);
        let extra = (!entry.used).then_some(entry.line);
        (known.unwrap_or(KNOWN.len()), after, extra)
    };
    entries.sort_by_key(rank);
    entries
}

/// A text with a key changed, and the line that the key is in, from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub text: String,
    pub line: u32,
}

/// The same text with another value in a key of this version. A key that isn't there goes to the
/// end of its section, and a section that isn't there to the end of the file.
///
/// The change is made by `toml_edit`, which keeps the comments and the spaces around everything.
/// A file that it would write in another way is refused, and so is a change that isn't this one.
pub fn with(text: &str, section: &str, key: &str, value: Value) -> Result<Changed, String> {
    let mut expected = parse(text)?;
    let found = expected.get(section).and_then(|table| table.get(key));
    if found == Some(&value) {
        return Ok(Changed {
            line: line_of_key(text, section, key).unwrap_or(1),
            text: text.to_owned(),
        });
    }
    let unexpected = || format!("a seção {section} tem uma forma que não sei mudar");
    let written = match &value {
        Value::String(word) => edit::Value::from(word.as_str()),
        Value::Boolean(on) => edit::Value::from(*on),
        Value::Integer(number) => edit::Value::from(*number),
        _ => return Err("tipo sem suporte".to_owned()),
    };
    // It has no mark at the start, and only one kind of line break.
    let plain = text
        .strip_prefix(MARK)
        .unwrap_or(text)
        .replace("\r\n", "\n");
    let mut document: DocumentMut = plain.parse().map_err(|_| unexpected())?;
    let as_it_was = document.to_string();
    if as_it_was.trim_end_matches('\n') != plain.trim_end_matches('\n') {
        return Err(unexpected());
    }
    put(&mut document, section, key, written).ok_or_else(unexpected)?;
    let changed = with_breaks_of(text, &plain, document.to_string());

    expected
        .entry(section)
        .or_insert_with(|| Value::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(unexpected)?
        .insert(key.to_owned(), value);
    match (parse(&changed), line_of_key(&changed, section, key)) {
        (Ok(document), Some(line)) if document == expected => Ok(Changed {
            text: changed,
            line,
        }),
        _ => Err(unexpected()),
    }
}

/// What some editors put at the start of a file.
const MARK: char = '\u{feff}';

/// Changes the document. `None` if the section is something else.
fn put(document: &mut DocumentMut, section: &str, key: &str, value: edit::Value) -> Option<()> {
    if !document.contains_key(section) {
        put_section(document, section, key, value);
        return Some(());
    }
    let table = document.get_mut(section)?.as_table_like_mut()?;
    if let Some(current) = table.get_mut(key) {
        let current = current.as_value_mut()?;
        let around = current.decor().clone();
        *current = value;
        *current.decor_mut() = around;
        return Some(());
    }
    if let Some(table) = document.get_mut(section)?.as_inline_table_mut() {
        put_inline(table, key, value);
        return Some(());
    }
    let above = document[section].as_table()?.position();
    let comments = above.map_or(String::new(), |above| take_comments(document, above));
    let key = Key::new(key).with_leaf_decor(Decor::new(comments, " "));
    let table = document.get_mut(section)?.as_table_mut()?;
    table.insert_formatted(&key, Item::Value(value));
    Some(())
}

/// A new section, after everything in the file.
fn put_section(document: &mut DocumentMut, section: &str, key: &str, value: edit::Value) {
    let mut before = document.trailing().as_str().unwrap_or_default().to_owned();
    if !before.is_empty() && !before.ends_with('\n') {
        before.push('\n');
    }
    if !before.is_empty() || !document.is_empty() {
        before.push('\n');
    }
    document.set_trailing("");
    let mut last = 0;
    each_table(document.as_table_mut(), &mut |table| {
        last = last.max(table.position().unwrap_or(0));
    });
    let mut table = edit::Table::new();
    table.set_position(Some(last + 1));
    table.decor_mut().set_prefix(before);
    table.insert(key, Item::Value(value));
    document.insert(section, Item::Table(table));
}

/// The space before the `}` stays there.
fn put_inline(table: &mut InlineTable, key: &str, mut value: edit::Value) {
    if let Some((_, last)) = table.iter_mut().last() {
        let after = last.decor().suffix().and_then(RawString::as_str);
        let after = after.unwrap_or_default().to_owned();
        if after.chars().all(|c| c == ' ' || c == '\t') {
            last.decor_mut().set_suffix("");
            value = value.decorated(" ", after);
        }
    }
    table.insert(key, value);
}

/// Takes the comments right below the last key of the section at `above`, which are of it too, from
/// what comes after them. If that is a header with nothing in between, they are about it, and stay.
fn take_comments(document: &mut DocumentMut, above: isize) -> String {
    let mut next: Option<isize> = None;
    each_table(document.as_table_mut(), &mut |table| {
        let after = table.position().filter(|position| *position > above);
        next = next.into_iter().chain(after).min();
    });
    let split = |text: &str| {
        let lines = text.split_inclusive('\n');
        let comments = lines.take_while(|line| line.trim_start().starts_with('#'));
        let (comments, rest) = text.split_at(comments.map(str::len).sum());
        (comments.to_owned(), rest.to_owned())
    };
    let mut taken = String::new();
    let Some(next) = next else {
        let (comments, rest) = split(document.trailing().as_str().unwrap_or_default());
        document.set_trailing(rest);
        taken = comments;
        if !taken.is_empty() && !taken.ends_with('\n') {
            taken.push('\n');
        }
        return taken;
    };
    each_table(document.as_table_mut(), &mut |table| {
        if table.position() != Some(next) {
            return;
        }
        let before = table.decor().prefix().and_then(RawString::as_str);
        let (comments, rest) = split(before.unwrap_or_default());
        if !rest.is_empty() {
            table.decor_mut().set_prefix(rest);
            taken = comments;
        }
    });
    taken
}

/// Every table that has a header, at any depth.
fn each_table(table: &mut edit::Table, visit: &mut dyn FnMut(&mut edit::Table)) {
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(table) => {
                visit(table);
                each_table(table, visit);
            }
            Item::ArrayOfTables(tables) => {
                for table in tables.iter_mut() {
                    visit(table);
                    each_table(table, visit);
                }
            }
            _ => {}
        }
    }
}

/// `changed`, with the line breaks that `text` had: the lines before and after the change are the
/// ones of `text`, byte by byte. `plain` is `text` as it was given to the library.
fn with_breaks_of(text: &str, plain: &str, mut changed: String) -> String {
    let last = plain.rsplit('\n').next().unwrap_or_default();
    let ended = changed
        .strip_suffix('\n')
        .map(|text| text.rsplit('\n').next());
    if !last.is_empty() && ended == Some(Some(last)) {
        // The library always ends the last line.
        changed.pop();
    }
    let mark = if text.starts_with(MARK) {
        "\u{feff}"
    } else {
        ""
    };
    let original: Vec<_> = text[mark.len()..].split_inclusive('\n').collect();
    let plain: Vec<_> = plain.split_inclusive('\n').collect();
    let lines: Vec<_> = changed.split_inclusive('\n').collect();
    let same = |(a, b): &(&&str, &&str)| a == b;
    let before = plain.iter().zip(&lines).take_while(same).count();
    let after = plain[before..]
        .iter()
        .rev()
        .zip(lines[before..].iter().rev());
    let after = after.take_while(same).count();
    let new = lines[before..lines.len() - after].concat();
    let new = match text.contains("\r\n") {
        true => new.replace('\n', "\r\n"),
        false => new,
    };
    let (start, end) = (&original[..before], &original[original.len() - after..]);
    [mark, &start.concat(), &new, &end.concat()].concat()
}

/// `text` with the values of another config, one of ishell-android or of another machine. The
/// section `[desktop]` stays, and so does what the format doesn't have. A key that the other
/// doesn't have gets its default.
pub fn merged(text: &str, other: &str) -> Result<String, String> {
    let other = parse(other)?;
    let mut merged = text.to_owned();
    let shared = KNOWN.iter().filter(|(section, _)| *section != "desktop");
    for (section, key) in
        shared.flat_map(|(section, keys)| keys.iter().map(move |key| (*section, *key)))
    {
        let table = other.get(section);
        let old = (key == "autosave_interval").then_some(OLD_INTERVAL);
        let mut names = std::iter::once(key).chain(old);
        let found = names.find_map(|name| table?.get(name)).cloned();
        // What no version writes is as if it weren't there.
        let found = found.filter(|value| match value {
            Value::String(word) => !word.contains(char::is_control),
            Value::Boolean(_) | Value::Integer(_) => true,
            _ => false,
        });
        let current = parse(&merged)?;
        let current = current.get(section).and_then(|table| table.get(key));
        let default = || {
            current?;
            typed(key, &Values::default().get(key)?)
        };
        match found.or_else(default) {
            Some(value) if current != Some(&value) => {
                merged = with(&merged, section, key, value)?.text;
            }
            _ => {}
        }
    }
    Ok(merged)
}

/// The line that this byte is in, from 1.
fn line_of(text: &str, at: usize) -> u32 {
    let before = text.as_bytes()[..at].iter();
    before.filter(|byte| **byte == b'\n').count() as u32 + 1
}

/// The line of a key, from 1.
fn line_of_key(text: &str, section: &str, key: &str) -> Option<u32> {
    let document = DeTable::parse(text).ok()?;
    let table = document.get_ref().get(section)?.get_ref().as_table()?;
    let (key, _) = table.get_key_value(key)?;
    Some(line_of(text, key.span().start))
}

fn parse(text: &str) -> Result<Table, String> {
    text.parse::<Table>().map_err(|error| reason(text, &error))
}

/// The error of the library has a drawing of the line, and this has to fit in one.
fn reason(text: &str, error: &toml::de::Error) -> String {
    match error.span().and_then(|span| text.get(..span.start)) {
        Some(before) => format!("linha {}", before.matches('\n').count() + 1),
        None => "não é TOML".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The warnings as they are shown.
    fn read(text: &str) -> Result<(Values, Vec<String>), String> {
        let (values, problems) = super::read(text)?;
        Ok((values, problems.into_iter().map(|p| p.text).collect()))
    }

    #[test]
    fn another_config_changes_the_values_and_nothing_else() {
        let text = "# meu\nschema_version = 1\n\n[look]\ntheme = \"nord\" # azul\nviz = \"wave\"\n\n\
                    [desktop]\nglyphs = \"nerd\"\n";
        let other = "[look]\ntheme = \"gruvbox\"\nfont = 14\npanes = [1]\nlyrics_style = \"a\\nb\"\n\
                     [playlist]\nintervalo = 60\n[desktop]\nglyphs = \"ascii\"\n[outra]\nx = 1\n";
        assert_eq!(
            merged(text, other).unwrap(),
            "# meu\nschema_version = 1\n\n[look]\ntheme = \"gruvbox\" # azul\nviz = \"bars\"\n\
             font = 14\n\n[desktop]\nglyphs = \"nerd\"\n\n[playlist]\nautosave_interval = 60\n"
        );
        // The same again, and its own, change nothing.
        let once = merged(text, other).unwrap();
        assert_eq!(merged(&once, other).unwrap(), once);
        assert_eq!(merged(text, text).unwrap(), text);
        assert!(merged(text, "[look").is_err());
    }

    fn with_theme(text: &str, theme: &str) -> Result<String, String> {
        let changed = with(text, "look", "theme", Value::String(theme.to_owned()));
        changed.map(|changed| changed.text)
    }

    fn theme(text: &str) -> String {
        read(text).unwrap().0.theme
    }

    #[test]
    fn what_is_missing_has_its_default() {
        for text in ["", "schema_version = 1\n", "[look]\ncover = \"ascii\"\n"] {
            assert_eq!(read(text), Ok((Values::default(), Vec::new())), "{text}");
        }
        let text = "[look]\ntheme = \"nord\"\n[desktop]\nglyphs = \"ascii\"\n";
        let (values, warnings) = read(text).unwrap();
        assert_eq!((&*values.theme, &*values.glyphs), ("nord", "ascii"));
        assert_eq!(warnings, [""; 0]);
    }

    #[test]
    fn what_nobody_reads_is_told() {
        let warnings = |text: &str| read(text).unwrap().1;
        for (text, expected) in [
            (
                "[look]\nglyphs = \"nerd\"\n",
                "glyphs em [look] é ignorado; use [desktop]",
            ),
            (
                "[desktop]\ntheme = \"nord\"\n",
                "theme em [desktop] é ignorado; use [look]",
            ),
            (
                "[look]\ntema = \"nord\"\n",
                "tema em [look] é ignorado; chave desconhecida",
            ),
            (
                "glyphs = \"nerd\"\n",
                "glyphs fora de seção é ignorado; use [desktop]",
            ),
            (
                "nada = 1\n",
                "nada fora de seção é ignorado; chave desconhecida",
            ),
            (
                "[visual]\ntheme = \"nord\"\n",
                "[visual] é ignorada; seção desconhecida",
            ),
            ("look = 1\n", "look é ignorado; use [look]"),
            (
                "[look]\n\"a\\u001b\" = 1\n",
                "a\\u{1b} em [look] é ignorado; chave desconhecida",
            ),
        ] {
            assert_eq!(warnings(text), [expected], "{text}");
            assert_eq!(read(text).unwrap().0, Values::default(), "{text}");
        }
        // The rest of the file counts.
        let text = "[look]\nglyphs = \"nerd\"\ntheme = \"nord\"\n";
        assert_eq!(theme(text), "nord");
    }

    #[test]
    fn the_old_name_of_the_interval_is_read_as_on_android() {
        let old = "intervalo é o nome antigo; use autosave_interval";
        for (text, seconds, expected) in [
            ("intervalo = 60\n", 60, vec![old]),
            // The current name wins, whatever the order.
            ("intervalo = 60\nautosave_interval = 90\n", 90, vec![old]),
            (
                "intervalo = 7\n",
                30,
                vec!["playlist.intervalo inválido, usando 30", old],
            ),
        ] {
            let (values, warnings) = read(&format!("[playlist]\n{text}")).unwrap();
            assert_eq!(values.autosave_interval, seconds, "{text}");
            assert_eq!(warnings, expected, "{text}");
        }
        // Changing it writes the current name, which is the one that counts from then on.
        let text = "[playlist]\nintervalo = 60\n";
        let changed = with(text, "playlist", "autosave_interval", Value::Integer(90));
        assert_eq!(
            read(&changed.unwrap().text).unwrap().0.autosave_interval,
            90
        );
    }

    /// The same file is of both, and the desktop doesn't complain of what is only for Android.
    #[test]
    fn the_keys_of_android_are_known() {
        let text = concat!(
            "schema_version = 1\n",
            "[look]\ntheme = \"nord\"\nviz = \"bars\"\ndensity = \"compact\"\n",
            "cover = \"pixel\"\nwallpaper = \"cava\"\nplayer_wallpaper = \"system\"\n",
            "player_cava = true\nwallpaper_dim = 40\nlyrics_style = \"cursor\"\nfont = 14\n",
            "panes = 80\nfullscreen = true\n",
            "[playlist]\nautosave = true\nautosave_interval = 60\n",
            "[history]\nhistory = true\n[lock]\nlock_on_screen_off = true\n",
            "[profile]\nnick = \"ana\"\n[desktop]\nglyphs = \"nerd\"\nviz_fps = 30\nmpris = false\n",
        );
        assert_eq!(read(text).unwrap().1, [""; 0]);
    }

    #[test]
    fn what_is_wrong_is_told() {
        let (values, warnings) = read("[look]\ntheme = \"x\"\n[desktop]\nglyphs = 1\n").unwrap();
        assert_eq!(values, Values::default());
        let expected = [
            "look.theme inválido, usando ishell",
            "desktop.glyphs inválido, usando unicode",
        ];
        assert_eq!(warnings, expected);
        assert_eq!(read("a = 1\n[look\n"), Err("linha 2".to_owned()));
    }

    #[test]
    fn the_autosave_is_a_boolean_and_a_step() {
        let autosave = |text: &str| {
            let (values, warnings) = read(&format!("[playlist]\n{text}")).unwrap();
            (values.autosave, values.autosave_interval, warnings.len())
        };
        assert_eq!(autosave(""), (true, 30, 0));
        let text = "autosave = false\nautosave_interval = 120\n";
        assert_eq!(autosave(text), (false, 120, 0));
        let text = "autosave = \"off\"\nautosave_interval = 15\n";
        assert_eq!(autosave(text), (true, 30, 2));
    }

    #[test]
    fn the_history_is_on_unless_it_is_off() {
        let history = |text: &str| {
            let (values, warnings) = read(text).unwrap();
            (values.history, warnings.join(" "))
        };
        assert_eq!(history(""), (true, String::new()));
        let text = "[history]\nhistory = false\n";
        assert_eq!(history(text), (false, String::new()));
        let warning = "history.history inválido, usando true".to_owned();
        assert_eq!(history("[history]\nhistory = 0\n"), (true, warning));
    }

    #[test]
    fn the_visualizer_and_the_wallpapers_have_the_values_of_android() {
        let look = |text: &str| read(&format!("[look]\n{text}")).unwrap();
        let (values, warnings) = look(
            "viz = \"wave\"\nwallpaper = \"image\"\nplayer_wallpaper = \"none\"\nplayer_cava = true\n",
        );
        assert_eq!(values.viz, "wave");
        // Not drawn here, but it stays: the file may come from Android, and go back.
        assert_eq!(values.wallpaper, "image");
        assert_eq!(values.player_wallpaper, "none");
        assert!(values.player_cava);
        let about = "image ainda não existe no desktop; usando mountains";
        assert_eq!(warnings, [format!("look.wallpaper {about}")]);
        assert_eq!(values.about_images().as_deref(), Some(about));
        let (values, warnings) = look("wallpaper = \"image\"\nplayer_wallpaper = \"image\"\n");
        assert_eq!(values.about_images(), Some(format!("{about} e cava")));
        assert_eq!(
            warnings[1],
            "look.player_wallpaper image ainda não existe no desktop; usando cava"
        );
        let (values, _) =
            look("viz = \"off\"\nwallpaper = \"image\"\nplayer_wallpaper = \"image\"\n");
        assert_eq!(values.about_images().as_deref(), Some(about));
        assert_eq!(Values::default().about_images(), None);
        let (values, warnings) = look("viz = \"full\"\nwallpaper = 3\nplayer_wallpaper = \"x\"\n");
        assert_eq!(values, Values::default());
        let expected = [
            "look.viz inválido, usando bars",
            "look.wallpaper inválido, usando none",
            "look.player_wallpaper inválido, usando cava",
        ];
        assert_eq!(warnings, expected);
    }

    #[test]
    fn the_frames_of_the_visualizer_have_a_limit() {
        let frames = |text: &str| {
            let (values, warnings) = read(&format!("[desktop]\n{text}")).unwrap();
            (values.viz_fps, warnings.len())
        };
        assert_eq!(frames(""), (30, 0));
        assert_eq!(frames("viz_fps = 5\n"), (5, 0));
        assert_eq!(frames("viz_fps = 60\n"), (60, 0));
        for wrong in ["4", "61", "316", "-30", "\"30\""] {
            assert_eq!(frames(&format!("viz_fps = {wrong}\n")), (30, 1), "{wrong}");
        }
    }

    #[test]
    fn another_section_has_its_own_values() {
        let before = "[playlist]\nautosave = true # sempre\n[look]\n";
        let after = with(before, "playlist", "autosave", Value::Boolean(false)).unwrap();
        let expected = "[playlist]\nautosave = false # sempre\n[look]\n";
        assert_eq!((&*after.text, after.line), (expected, 2));
        let value = Value::Integer(60);
        let after = with(&after.text, "playlist", "autosave_interval", value).unwrap();
        let expected = "[playlist]\nautosave = false # sempre\nautosave_interval = 60\n[look]\n";
        assert_eq!((&*after.text, after.line), (expected, 3));
    }

    #[test]
    fn a_new_key_goes_to_the_end_of_its_section() {
        for (before, after, line) in [
            (
                "[look]\nviz = \"off\" # nada\n\n# a playlist\n[playlist]\nautosave = true\n",
                "[look]\nviz = \"off\" # nada\ntheme = \"nord\"\n\n# a playlist\n[playlist]\nautosave = true\n",
                3,
            ),
            // A key that is commented out is still of the section.
            (
                "[look]\nviz = \"off\"\n# cover = \"full\"\n\n[playlist]\n",
                "[look]\nviz = \"off\"\n# cover = \"full\"\ntheme = \"nord\"\n\n[playlist]\n",
                4,
            ),
            // What is right above a header is about what comes after it.
            (
                "[look]\nviz = \"off\"\n# salva sozinho\n[playlist]\n",
                "[look]\nviz = \"off\"\ntheme = \"nord\"\n# salva sozinho\n[playlist]\n",
                3,
            ),
            (
                "[look]\nx = [\n  1,\n]\nviz = \"off\"",
                "[look]\nx = [\n  1,\n]\nviz = \"off\"\ntheme = \"nord\"\n",
                6,
            ),
            (
                "[look]\r\nviz = \"off\"\r\n",
                "[look]\r\nviz = \"off\"\r\ntheme = \"nord\"\r\n",
                3,
            ),
        ] {
            let changed = with(before, "look", "theme", Value::String("nord".to_owned()));
            let changed = changed.unwrap();
            assert_eq!((&*changed.text, changed.line), (after, line));
        }
    }

    #[test]
    fn a_new_theme_changes_nothing_else() {
        let cases = [
            ("", "[look]\ntheme = \"nord\"\n"),
            (
                "schema_version = 1\n",
                "schema_version = 1\n\n[look]\ntheme = \"nord\"\n",
            ),
            ("a = 1", "a = 1\n\n[look]\ntheme = \"nord\"\n"),
            (
                "# meu\n[look] # aparência\nviz = \"wave\"\n",
                "# meu\n[look] # aparência\nviz = \"wave\"\ntheme = \"nord\"\n",
            ),
            ("[look]", "[look]\ntheme = \"nord\"\n"),
            (
                "[look]\n  theme = 'gruvbox'   # o de sempre\n[x]\ntheme = \"y\"\n",
                "[look]\n  theme = \"nord\"   # o de sempre\n[x]\ntheme = \"y\"\n",
            ),
            ("look.theme = 3\n", "look.theme = \"nord\"\n"),
            ("look = {theme = \"x\"}\n", "look = {theme = \"nord\"}\n"),
            // The same value stays as it is written.
            ("[look]\ntheme = 'nord'", "[look]\ntheme = 'nord'"),
            // The last line has no end, and stays so.
            (
                "[look]\ntheme = \"x\"\n[a]\nb = 1",
                "[look]\ntheme = \"nord\"\n[a]\nb = 1",
            ),
            (
                "\u{feff}[look]\ntheme = 1\n",
                "\u{feff}[look]\ntheme = \"nord\"\n",
            ),
        ];
        for (before, after) in cases {
            assert_eq!(with_theme(before, "nord").as_deref(), Ok(after), "{before}");
            assert_eq!(theme(after), "nord");
        }
    }

    /// Each one with a new value, and with a new key.
    #[test]
    fn a_change_keeps_how_the_rest_is_written() {
        let nord = || Value::String("nord".to_owned());
        for (before, theme, viz) in [
            // A comment at the end of the line.
            (
                "[look] # a\ntheme   =  \"x\"  # b \"c\" = [\n\n[z]\n",
                "[look] # a\ntheme   =  \"nord\"  # b \"c\" = [\n\n[z]\n",
                "[look] # a\ntheme   =  \"x\"  # b \"c\" = [\nviz = \"nord\"\n\n[z]\n",
            ),
            // An inline table.
            (
                "a = 1\nlook = { font = 14, theme = \"x\" } # b\n\n[z]\nc = { d = 1 }\n",
                "a = 1\nlook = { font = 14, theme = \"nord\" } # b\n\n[z]\nc = { d = 1 }\n",
                "a = 1\nlook = { font = 14, theme = \"x\", viz = \"nord\" } # b\n\n[z]\nc = { d = 1 }\n",
            ),
            // An array in many lines, which has what looks like a header and a key.
            (
                "[look]\nx = [\n  \"[look]\", # um\n\n  \"theme = 1\",\n]\ntheme = \"x\"\ny = [\n  2,\n]\n",
                "[look]\nx = [\n  \"[look]\", # um\n\n  \"theme = 1\",\n]\ntheme = \"nord\"\ny = [\n  2,\n]\n",
                "[look]\nx = [\n  \"[look]\", # um\n\n  \"theme = 1\",\n]\ntheme = \"x\"\ny = [\n  2,\n]\nviz = \"nord\"\n",
            ),
            // Names in quotes.
            (
                "[\"look\"]\n\"theme\" = 'x'\n'a b' = 1\n[\"y.z\"]\nc = 1\n",
                "[\"look\"]\n\"theme\" = \"nord\"\n'a b' = 1\n[\"y.z\"]\nc = 1\n",
                "[\"look\"]\n\"theme\" = 'x'\n'a b' = 1\nviz = \"nord\"\n[\"y.z\"]\nc = 1\n",
            ),
            // The line breaks of Windows, one in a text of many lines and one of the others.
            (
                "# a\r\n[look]\r\ntheme = \"x\" # b\r\n# c\r\n\r\n[z]\nd = \"\"\"\r\ne\r\n\"\"\"\r\n",
                "# a\r\n[look]\r\ntheme = \"nord\" # b\r\n# c\r\n\r\n[z]\nd = \"\"\"\r\ne\r\n\"\"\"\r\n",
                "# a\r\n[look]\r\ntheme = \"x\" # b\r\n# c\r\nviz = \"nord\"\r\n\r\n[z]\nd = \"\"\"\r\ne\r\n\"\"\"\r\n",
            ),
            // The section is the last thing in the file, whose last line has no end.
            (
                "[z]\na = 1\n\n# b\n[look]\ntheme = \"x\"\n# c",
                "[z]\na = 1\n\n# b\n[look]\ntheme = \"nord\"\n# c",
                "[z]\na = 1\n\n# b\n[look]\ntheme = \"x\"\n# c\nviz = \"nord\"\n",
            ),
            // One section inside another, and out of order.
            (
                "[look.a]\nb = 1\n[z]\n[look]\ntheme = \"x\"\n\n[[z.c]]\n# d\n",
                "[look.a]\nb = 1\n[z]\n[look]\ntheme = \"nord\"\n\n[[z.c]]\n# d\n",
                "[look.a]\nb = 1\n[z]\n[look]\ntheme = \"x\"\nviz = \"nord\"\n\n[[z.c]]\n# d\n",
            ),
        ] {
            for (key, after) in [("theme", theme), ("viz", viz)] {
                let changed = with(before, "look", key, nord()).unwrap();
                assert_eq!(changed.text, after);
                let line = changed.text.lines().nth(changed.line as usize - 1);
                assert!(line.unwrap().contains(key), "{line:?}");
            }
        }
    }

    /// A section that isn't there comes after everything, comments included.
    #[test]
    fn a_new_section_is_the_last_thing_in_the_file() {
        for (before, after) in [
            ("# só isto", "# só isto\n\n[look]\ntheme = \"nord\"\n"),
            // What looks like the section is the text of a key.
            (
                "x = \"\"\"\n[look]\n\"\"\"\n",
                "x = \"\"\"\n[look]\n\"\"\"\n\n[look]\ntheme = \"nord\"\n",
            ),
            (
                "[a]\r\nb = 1\r\n\r\n# fim\r\n",
                "[a]\r\nb = 1\r\n\r\n# fim\r\n\r\n[look]\r\ntheme = \"nord\"\r\n",
            ),
            (
                "[b]\n[a]\n[b.c]\nd = 1\n",
                "[b]\n[a]\n[b.c]\nd = 1\n\n[look]\ntheme = \"nord\"\n",
            ),
        ] {
            assert_eq!(with_theme(before, "nord").as_deref(), Ok(after));
        }
        assert_eq!(
            with_theme("look = {}\n", "nord").as_deref(),
            Ok("look = { theme = \"nord\" }\n")
        );
    }

    #[test]
    fn what_it_does_not_understand_is_refused() {
        for text in [
            "look = 1\n",
            "[[look]]\nviz = \"off\"\n",
            "look.theme.a = 1\n",
            // It would be written in another order.
            "a.b = 1\nc = 2\na.d = 3\n",
            "a = \n",
        ] {
            assert!(with_theme(text, "nord").is_err(), "{text}");
        }
    }

    #[test]
    fn every_key_is_shown_with_its_line_and_what_is_wrong_with_it() {
        let text = concat!(
            "schema_version = 1\nsolta = 1\n",
            "[look]\nfont = 14\nviz = \"x\"\ntheme = \"nord\"\nglyphs = \"nerd\"\n",
            "[lock]\nlock_on_screen_off = true\n[visual]\na = [1,\n 2]\n",
        );
        let (values, problems) = super::read(text).unwrap();
        let entries = entries(text, &values, &problems);
        let shown: Vec<_> = entries
            .iter()
            .map(|entry| {
                let place = entry.line.map_or(String::new(), |line| format!(" :{line}"));
                let warning = entry.warning.as_deref().unwrap_or("");
                let used = if entry.used { "" } else { " -" };
                let (section, key, value) = (&entry.section, &entry.key, &entry.value);
                format!("{section}.{key}={value}{place}{used} {warning}")
            })
            .map(|line| line.trim_end().to_owned())
            .collect();
        let expected = [
            "look.theme=nord :6",
            "look.viz=bars :5 look.viz inválido, usando bars",
            "look.wallpaper=none",
            "look.player_wallpaper=cava",
            "look.player_cava=off",
            "look.lyrics_style=cursor",
            "look.font=14 :4 -",
            "look.glyphs=nerd :7 - glyphs em [look] é ignorado; use [desktop]",
            "playlist.autosave=on",
            "playlist.autosave_interval=30",
            "history.history=on",
            "lock.lock_on_screen_off=on :9 -",
            "profile.nick=",
            "desktop.glyphs=unicode",
            "desktop.viz_fps=30",
            "desktop.mpris=on",
            ".solta=1 :2 - solta fora de seção é ignorado; chave desconhecida",
            "visual.a=[1,2] :11 - [visual] é ignorada; seção desconhecida",
        ];
        assert_eq!(shown, expected);
    }

    #[test]
    fn the_nick_is_one_word_as_on_android() {
        for (typed, saved) in [
            ("ana", "ana"),
            (" ana ", "ana"),
            ("", ""),
            ("a\"\\b", "a\"\\b"),
        ] {
            let value = super::typed("nick", typed).unwrap();
            let changed = with("", "profile", "nick", value).unwrap();
            assert_eq!(read(&changed.text).unwrap().0.nick, saved, "{typed}");
        }
        for wrong in ["ana lia", "a\tb", "dezessete-letras!"] {
            assert_eq!(super::typed("nick", wrong), None, "{wrong}");
        }
        let (values, warnings) = read("[profile]\nnick = \"ana lia\"\n").unwrap();
        assert_eq!(values.nick, "");
        assert_eq!(warnings, ["profile.nick inválido, usando nenhum"]);
    }

    /// What is offered is what is taken.
    #[test]
    fn every_option_is_a_value() {
        for (_, key) in USED {
            for option in ishell_proto::config::options(key) {
                assert!(super::typed(key, option).is_some(), "{key}={option}");
            }
            let default = Values::default().get(key).unwrap();
            assert!(super::typed(key, &default).is_some(), "{key}={default}");
        }
    }
}
