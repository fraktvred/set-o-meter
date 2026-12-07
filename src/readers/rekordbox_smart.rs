//! rekordbox smart playlists, evaluated as pyrekordbox 0.5 did for the Python app (`masterdb/smartlist.py`,
//! `SmartList.filter_clause`): the same SQL its SQLAlchemy expressions compiled to, written here as text.
//!
//! pyrekordbox's rules are kept as they are, quirks included, because the Python app used them: BPM is compared with
//! the stored BPM × 100, "contains" on the album artist means "equals", a date compares as text against Python's
//! rendering of midnight (local midnight in UTC for "date created"), and a condition Python could not build is an
//! error that fails the whole read. rbox's own `SmartList` differs (property names, BPM, dates, NULLs), so it isn't
//! used. **Untested against rekordbox itself**, as in 1.x: no library at hand had a smart playlist.

use chrono::{Duration, Local, NaiveDate, NaiveDateTime, TimeZone};

/// One condition of the playlist's XML, as rekordbox writes it.
struct Condition {
    property: String,
    operator: i64,
    unit: String,
    left: String,
    right: String,
}

const EQUAL: i64 = 1;
const NOT_EQUAL: i64 = 2;
const GREATER: i64 = 3;
const LESS: i64 = 4;
const IN_RANGE: i64 = 5;
const IN_LAST: i64 = 6;
const NOT_IN_LAST: i64 = 7;
const CONTAINS: i64 = 8;
const NOT_CONTAINS: i64 = 9;
const STARTS_WITH: i64 = 10;
const ENDS_WITH: i64 = 11;

const STR_OPS: &[i64] = &[EQUAL, NOT_EQUAL, CONTAINS, NOT_CONTAINS, STARTS_WITH, ENDS_WITH];
const NUM_OPS: &[i64] = &[EQUAL, NOT_EQUAL, GREATER, LESS, IN_RANGE];
const DATE_OPS: &[i64] = &[EQUAL, NOT_EQUAL, GREATER, LESS, IN_RANGE, IN_LAST, NOT_IN_LAST];

/// What a property is compared through, and how its values are converted (pyrekordbox's `TYPE_CONVERSION`).
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A text column of djmdContent.
    Text(&'static str),
    /// An integer column of djmdContent: values are Python `int`s.
    Number(&'static str),
    /// A text column holding a date: values are Python datetimes, bound as `isoformat(" ")`.
    Date(&'static str),
    /// `created_at`: pyrekordbox's DateTime column, which binds through its own `datetime_to_str`.
    Created,
    /// A name in another table, through djmdContent's foreign key: an association proxy.
    Proxy {
        table: &'static str,
        key: &'static str,
        column: &'static str,
    },
    /// The album's artist: a proxy through the album.
    AlbumArtist,
    /// My Tag ids, a collection proxy over djmdSongMyTag.
    MyTag,
    /// mixName: Python warned and left the condition out.
    Skipped,
}

/// pyrekordbox's `VALID_OPS` and `PROPERTY_COLUMN_MAP`, by property name.
fn property(name: &str) -> Option<(Kind, &'static [i64])> {
    let artist = |key| Kind::Proxy {
        table: "djmdArtist",
        key,
        column: "Name",
    };
    Some(match name {
        "artist" => (artist("ArtistID"), STR_OPS),
        "album" => (
            Kind::Proxy {
                table: "djmdAlbum",
                key: "AlbumID",
                column: "Name",
            },
            STR_OPS,
        ),
        "albumArtist" => (Kind::AlbumArtist, STR_OPS),
        "originalArtist" => (artist("OrgArtistID"), STR_OPS),
        "bpm" => (Kind::Number("BPM"), NUM_OPS),
        "grouping" => (Kind::Text("ColorID"), &[EQUAL, NOT_EQUAL]),
        "comments" => (Kind::Text("Commnt"), STR_OPS),
        "producer" => (artist("ComposerID"), STR_OPS),
        "stockDate" => (Kind::Date("StockDate"), DATE_OPS),
        "dateCreated" => (Kind::Created, DATE_OPS),
        "counter" => (Kind::Number("DJPlayCount"), NUM_OPS),
        "fileName" => (Kind::Text("FileNameL"), STR_OPS),
        "genre" => (
            Kind::Proxy {
                table: "djmdGenre",
                key: "GenreID",
                column: "Name",
            },
            STR_OPS,
        ),
        "key" => (
            Kind::Proxy {
                table: "djmdKey",
                key: "KeyID",
                column: "ScaleName",
            },
            STR_OPS,
        ),
        "label" => (
            Kind::Proxy {
                table: "djmdLabel",
                key: "LabelID",
                column: "Name",
            },
            STR_OPS,
        ),
        "mixName" => (Kind::Skipped, STR_OPS),
        "myTag" => (Kind::MyTag, &[CONTAINS, NOT_CONTAINS]),
        "rating" => (Kind::Number("Rating"), NUM_OPS),
        "dateReleased" => (Kind::Date("ReleaseDate"), DATE_OPS),
        "remixedBy" => (artist("RemixerID"), STR_OPS),
        "duration" => (Kind::Number("Length"), NUM_OPS),
        "name" => (Kind::Text("Title"), STR_OPS),
        "year" => (Kind::Number("ReleaseYear"), NUM_OPS),
        _ => return None,
    })
}

/// A value after pyrekordbox's conversion: None for an empty ValueLeft.
#[derive(Clone, Debug)]
enum Value {
    Null,
    Text(String),
    Int(i64),
    /// A naive datetime in local time, as Python's `datetime.strptime` and `datetime.now()` give.
    Date(NaiveDateTime),
}

/// Python's `int(text)`: surrounding whitespace allowed, a sign, digits.
fn py_int(text: &str) -> Result<i64, String> {
    crate::engine::py_strip(text)
        .parse()
        .map_err(|_| format!("invalid literal for int(): {text:?}"))
}

/// Python's `datetime.strptime(text, "%Y-%m-%d")`: four-digit year, month and day of one or two digits.
fn py_date(text: &str) -> Result<NaiveDateTime, String> {
    let bad = || format!("time data {text:?} does not match format '%Y-%m-%d'");
    let parts: Vec<&str> = text.split('-').collect();
    let digits = |s: &str, lengths: &[usize]| lengths.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    if parts.len() != 3 || !digits(parts[0], &[4]) || !digits(parts[1], &[1, 2]) || !digits(parts[2], &[1, 2]) {
        return Err(bad());
    }
    let n = |s: &str| s.parse::<u32>().map_err(|_| bad());
    let date = NaiveDate::from_ymd_opt(parts[0].parse().map_err(|_| bad())?, n(parts[1])?, n(parts[2])?);
    Ok(date.ok_or_else(bad)?.and_hms_opt(0, 0, 0).expect("midnight"))
}

/// pyrekordbox's `_get_condition_values`: the left value converted (an error fails the read), the right one converted
/// if it can be, else kept as text; an empty left value is None.
fn values(c: &Condition, kind: Kind) -> Result<(Value, Value), String> {
    let convert = |text: &str| -> Result<Value, String> {
        if c.operator == IN_LAST || c.operator == NOT_IN_LAST {
            return py_int(text).map(Value::Int);
        }
        match kind {
            Kind::Number(_) => py_int(text).map(Value::Int),
            Kind::Date(_) | Kind::Created => py_date(text).map(Value::Date),
            _ => Ok(Value::Text(text.to_string())),
        }
    };
    let left = if c.left.is_empty() {
        Value::Null
    } else {
        convert(&c.left)?
    };
    let right = if c.right.is_empty() {
        Value::Text(String::new())
    } else {
        convert(&c.right).unwrap_or_else(|_| Value::Text(c.right.clone()))
    };
    Ok((left, right))
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A naive local time as UTC, as Python's `astimezone()` reads a naive datetime: the earlier of two readings in the
/// hour clocks go back, and in the hour they skip, the offset from before the change. The rekordbox reader's dates
/// use it too.
pub(crate) fn local_to_utc(naive: NaiveDateTime) -> NaiveDateTime {
    match Local.from_local_datetime(&naive).earliest() {
        Some(local) => local.naive_utc(),
        None => {
            let before = Local.from_local_datetime(&(naive - Duration::hours(3))).earliest();
            let offset = before.map_or(0, |b| i64::from(b.offset().local_minus_utc()));
            naive - Duration::seconds(offset)
        }
    }
}

/// Python's `datetime.isoformat(sep)`: microseconds only when there are any.
fn isoformat(dt: NaiveDateTime, sep: char) -> String {
    let micros = dt.and_utc().timestamp_subsec_micros();
    let fraction = if micros == 0 {
        String::new()
    } else {
        format!(".{micros:06}")
    };
    format!("{}{sep}{}{fraction}", dt.format("%Y-%m-%d"), dt.format("%H:%M:%S"))
}

/// A value as SQL, the way pyrekordbox bound it for this column.
fn literal(value: &Value, kind: Kind) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Text(text) => quote(text),
        Value::Int(n) => n.to_string(),
        // SQLAlchemy's SQLite storage format for a datetime bound to a text column: always six digits of microseconds.
        Value::Date(dt) if kind != Kind::Created => quote(&dt.format("%Y-%m-%d %H:%M:%S%.6f").to_string()),
        // pyrekordbox's datetime_to_str: the time in UTC, its last nine characters ("SS+00:00", or the last three
        // digits of the microseconds and "+00:00") cut off, then " +00:00".
        Value::Date(dt) => {
            let text = format!("{}+00:00", isoformat(local_to_utc(*dt), ' '));
            quote(&format!("{} +00:00", &text[..text.len() - 9]))
        }
    }
}

/// The comparison of `column` with the values, for an operator that compares directly.
fn compare(column: &str, op: i64, left: &Value, right: &Value, kind: Kind) -> Result<String, String> {
    let null_only = || Err("Only '=' and '!=' can be used with None".to_string());
    let (l, r) = (literal(left, kind), literal(right, kind));
    let is_null = matches!(left, Value::Null);
    Ok(match op {
        EQUAL if is_null => format!("{column} IS NULL"),
        NOT_EQUAL if is_null => format!("{column} IS NOT NULL"),
        EQUAL => format!("{column} = {l}"),
        NOT_EQUAL => format!("{column} != {l}"),
        IN_RANGE => format!("{column} BETWEEN {l} AND {r}"),
        _ if is_null => return null_only(),
        GREATER => format!("{column} > {l}"),
        LESS => format!("{column} < {l}"),
        CONTAINS => format!("({column} LIKE '%' || {l} || '%')"),
        NOT_CONTAINS => format!("({column} NOT LIKE '%' || {l} || '%')"),
        STARTS_WITH => format!("({column} LIKE {l} || '%')"),
        ENDS_WITH => format!("({column} LIKE '%' || {l})"),
        _ => return Err(format!("Unknown operator '{op}'")),
    })
}

/// An association proxy's comparison: through the row its key points to. Equality with None also matches rows
/// without one; "doesn't contain" is the negated "contains".
fn proxy(
    table: &str,
    key_column: &str,
    inner: &dyn Fn(i64) -> Result<String, String>,
    op: i64,
    null: bool,
) -> Result<String, String> {
    let exists = |condition: String| {
        format!("EXISTS (SELECT 1 FROM \"{table}\" WHERE \"{table}\".\"ID\" = {key_column} AND {condition})")
    };
    Ok(match op {
        EQUAL if null => format!("({}) OR {key_column} IS NULL", exists(inner(EQUAL)?)),
        NOT_CONTAINS => format!("NOT ({})", exists(inner(CONTAINS)?)),
        _ => exists(inner(op)?),
    })
}

/// One condition's SQL; None for a condition Python left out.
fn condition(c: &Condition, now: NaiveDateTime) -> Result<Option<String>, String> {
    let (kind, ops) = property(&c.property).ok_or_else(|| format!("Invalid property: '{}'", c.property))?;
    if !ops.contains(&c.operator) {
        return Err(format!("Invalid operator '{}' for '{}'", c.operator, c.property));
    }
    if c.operator == IN_RANGE && c.right.is_empty() {
        return Err(format!("Operator '{}' requires `value_right`", c.operator));
    }
    if kind == Kind::Skipped {
        return Ok(None);
    }
    let (mut left, right) = values(c, kind)?;
    let null = matches!(left, Value::Null);
    let op = c.operator;
    if op == IN_LAST || op == NOT_IN_LAST {
        let Value::Int(days) = left else {
            return Err("unsupported type for relativedelta".into());
        };
        match c.unit.as_str() {
            "day" => left = Value::Date(now - Duration::days(days)),
            "month" => return Err("no attribute 'month' on a column".into()),
            unit => return Err(format!("Unknown unit '{unit}'")),
        }
    }
    let op = match op {
        IN_LAST => GREATER,
        NOT_IN_LAST => LESS,
        op => op,
    };
    let content = |column: &str| format!("\"djmdContent\".\"{column}\"");
    let sql = match kind {
        Kind::Text(column) | Kind::Number(column) | Kind::Date(column) => {
            compare(&content(column), op, &left, &right, kind)?
        }
        Kind::Created => compare("\"djmdContent\".created_at", op, &left, &right, kind)?,
        Kind::Proxy { table, key, column } => {
            let target = format!("\"{table}\".\"{column}\"");
            let inner = |op| compare(&target, op, &left, &right, kind);
            proxy(table, &content(key), &inner, op, null)?
        }
        Kind::AlbumArtist => {
            // A proxy of a proxy: "contains" compiled to the inner equality (so an empty value doesn't also match tracks
            // without an album), and starts / ends with raised in Python.
            let artist = |op| {
                let inner = |op| compare("\"djmdArtist\".\"Name\"", op, &left, &right, kind);
                proxy("djmdArtist", "\"djmdAlbum\".\"AlbumArtistID\"", &inner, op, null)
            };
            let wrap = |op| artist(op).map(|s| format!("({s})"));
            let album = |op, null| proxy("djmdAlbum", &content("AlbumID"), &wrap, op, null);
            match op {
                STARTS_WITH | ENDS_WITH => return Err("NotImplementedError: startswith / endswith".into()),
                CONTAINS => album(EQUAL, false)?,
                NOT_CONTAINS => format!("NOT ({})", album(EQUAL, false)?),
                op => album(op, null)?,
            }
        }
        Kind::MyTag => {
            let Value::Text(id) = &left else {
                return Err("int() argument must be a string, not 'NoneType'".into());
            };
            let n = py_int(id)?;
            let id = if n < 0 { (n + (1 << 32)).to_string() } else { id.clone() };
            let like = format!("(\"djmdSongMyTag\".\"MyTagID\" LIKE '%' || {} || '%')", quote(&id));
            let exists = format!(
                "EXISTS (SELECT 1 FROM \"djmdSongMyTag\" WHERE \"djmdContent\".\"ID\" = \"djmdSongMyTag\".\"ContentID\" AND {like})"
            );
            if op == NOT_CONTAINS {
                format!("NOT ({exists})")
            } else {
                exists
            }
        }
        Kind::Skipped => unreachable!("returned above"),
    };
    Ok(Some(sql))
}

/// The WHERE clause that selects a smart playlist's djmdContent rows, or None when it selects every row (no condition
/// Python could use). An error is a smart list Python couldn't evaluate either.
pub fn where_clause(xml: &str) -> Result<Option<String>, String> {
    where_clause_at(xml, Local::now().naive_local())
}

pub(crate) fn where_clause_at(xml: &str, now: NaiveDateTime) -> Result<Option<String>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let attribute = |node: roxmltree::Node, name: &str| -> Result<String, String> {
        node.attribute(name)
            .map(String::from)
            .ok_or_else(|| format!("missing attribute {name}"))
    };
    let mut conditions = Vec::new();
    for child in root.children().filter(|n| n.has_tag_name("CONDITION")) {
        conditions.push(Condition {
            property: attribute(child, "PropertyName")?,
            operator: py_int(&attribute(child, "Operator")?)?,
            unit: attribute(child, "ValueUnit")?,
            left: attribute(child, "ValueLeft")?,
            right: attribute(child, "ValueRight")?,
        });
    }
    py_int(&attribute(root, "Id")?)?;
    let all = py_int(&attribute(root, "LogicalOperator")?)? == 1;
    py_int(&attribute(root, "AutomaticUpdate")?)?;
    let mut parts = Vec::new();
    for c in &conditions {
        if let Some(sql) = condition(c, now)? {
            parts.push(format!("({sql})"));
        }
    }
    Ok((!parts.is_empty()).then(|| parts.join(if all { " AND " } else { " OR " })))
}

#[cfg(test)]
mod tests {
    //! Smart lists on an invented plain database. These cases, and 700 more, were checked against pyrekordbox 0.5
    //! itself on the day of the port: the same tracks, and an error where Python raised.
    use super::*;

    fn db() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE djmdArtist (ID TEXT PRIMARY KEY, Name TEXT);
             CREATE TABLE djmdAlbum (ID TEXT PRIMARY KEY, Name TEXT, AlbumArtistID TEXT);
             CREATE TABLE djmdContent (ID TEXT PRIMARY KEY, Title TEXT, ArtistID TEXT, AlbumID TEXT, BPM INTEGER,
                                       StockDate TEXT);
             INSERT INTO djmdArtist VALUES ('1', 'Kalt & Weit'), ('2', 'Mira Sol');
             INSERT INTO djmdAlbum VALUES ('1', 'Nebel', '2');
             INSERT INTO djmdContent VALUES
               ('101', 'Nebelbank', '1', '1', 12400, '2024-01-02'),
               ('102', 'Glass Room', '2', NULL, 12800, '2024-01-02 00:00:00.000000'),
               ('103', 'it''s late', NULL, NULL, NULL, NULL);",
        )
        .unwrap();
        db
    }

    fn smart(conditions: &[(&str, i64, &str, &str, &str)], logical: i64) -> String {
        let conditions: String = conditions
            .iter()
            .map(|(p, o, u, l, r)| {
                format!(
                    r#"<CONDITION PropertyName="{p}" Operator="{o}" ValueUnit="{u}" ValueLeft="{l}" ValueRight="{r}"/>"#
                )
            })
            .collect();
        format!(r#"<NODE Id="-1" LogicalOperator="{logical}" AutomaticUpdate="0">{conditions}</NODE>"#)
    }

    /// The ids a smart list selects, in table order, or Err when Python couldn't evaluate it.
    fn ids(conditions: &[(&str, i64, &str, &str, &str)], logical: i64) -> Result<Vec<String>, String> {
        let filter = where_clause(&smart(conditions, logical))?.unwrap_or_else(|| "1".into());
        let db = db();
        let mut stmt = db
            .prepare(&format!("SELECT ID FROM djmdContent WHERE {filter}"))
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        Ok(rows.map(Result::unwrap).collect())
    }

    #[test]
    fn conditions_select_what_pyrekordbox_selected() {
        assert_eq!(ids(&[("bpm", GREATER, "", "12500", "")], 1).unwrap(), ["102"]); // the stored BPM × 100
        assert_eq!(ids(&[("artist", CONTAINS, "", "weit", "")], 1).unwrap(), ["101"]); // LIKE ignores ASCII case
        assert_eq!(
            ids(&[("artist", NOT_CONTAINS, "", "weit", "")], 1).unwrap(),
            ["102", "103"]
        );
        assert_eq!(ids(&[("artist", EQUAL, "", "", "")], 1).unwrap(), ["103"]); // empty: no artist at all
        assert_eq!(
            ids(&[("albumArtist", CONTAINS, "", "Mira", "")], 1).unwrap(),
            Vec::<String>::new()
        ); // means "equals"
        assert_eq!(
            ids(&[("albumArtist", CONTAINS, "", "Mira Sol", "")], 1).unwrap(),
            ["101"]
        );
        assert_eq!(ids(&[("name", EQUAL, "", "it's late", "")], 1).unwrap(), ["103"]);
        // A date compares as text with Python's rendering of midnight.
        assert_eq!(ids(&[("stockDate", EQUAL, "", "2024-01-02", "")], 1).unwrap(), ["102"]);
        let either = [("bpm", EQUAL, "", "12400", ""), ("name", STARTS_WITH, "", "glass", "")];
        assert_eq!(ids(&either, 2).unwrap(), ["101", "102"]);
        assert_eq!(ids(&either, 1).unwrap(), Vec::<String>::new());
        // mixName was left out with a warning: nothing left means every track.
        assert_eq!(
            ids(&[("mixName", EQUAL, "", "x", "")], 1).unwrap(),
            ["101", "102", "103"]
        );
    }

    #[test]
    fn what_python_could_not_build_is_an_error() {
        for bad in [
            ("stockDate", IN_LAST, "month", "3", ""), // a column has no .month
            ("stockDate", IN_LAST, "week", "3", ""),
            ("myTag", CONTAINS, "", "", ""),
            ("nope", EQUAL, "", "x", ""),
            ("bpm", CONTAINS, "", "1", ""),
            ("bpm", IN_RANGE, "", "1", ""),
            ("bpm", EQUAL, "", "fast", ""),
            ("bpm", GREATER, "", "", ""), // None only compares with = and !=
            ("albumArtist", STARTS_WITH, "", "M", ""),
            ("stockDate", EQUAL, "", "2024-02-30", ""),
        ] {
            assert!(ids(&[bad], 1).is_err(), "{bad:?}");
        }
        assert!(where_clause("<NODE LogicalOperator=\"1\" AutomaticUpdate=\"0\"/>").is_err());
    }

    #[test]
    fn in_last_counts_back_from_now_in_local_time() {
        let now = NaiveDate::from_ymd_opt(2024, 1, 5)
            .unwrap()
            .and_hms_micro_opt(10, 30, 0, 250)
            .unwrap();
        let clause = where_clause_at(&smart(&[("stockDate", IN_LAST, "day", "3", "")], 1), now).unwrap();
        assert_eq!(
            clause.as_deref(),
            Some("(\"djmdContent\".\"StockDate\" > '2024-01-02 10:30:00.000250')")
        );
    }
}
