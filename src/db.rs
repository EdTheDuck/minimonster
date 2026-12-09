//! Token ledger in SQLite.

use crate::parsers::UsageEvent;
use rusqlite::{Connection, Result};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

const SCHEMA_V1: &str = "
CREATE TABLE usage_event (
  id          INTEGER PRIMARY KEY,
  dedupe_key  TEXT    NOT NULL UNIQUE,
  source      TEXT    NOT NULL,
  model       TEXT,
  session_id  TEXT,
  ts          TEXT    NOT NULL,
  input       INTEGER NOT NULL DEFAULT 0,
  output      INTEGER NOT NULL DEFAULT 0,
  cache_read  INTEGER NOT NULL DEFAULT 0,
  cache_write INTEGER NOT NULL DEFAULT 0,
  reasoning   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX usage_event_ts ON usage_event(ts);
CREATE TABLE file_cursor (
  path        TEXT    PRIMARY KEY,
  byte_offset INTEGER NOT NULL,
  state       TEXT
);
CREATE TABLE pet (
  id      INTEGER PRIMARY KEY,
  species TEXT NOT NULL,
  name    TEXT,
  born_at TEXT NOT NULL
);
INSERT INTO pet (species, born_at) VALUES ('imp', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
PRAGMA user_version = 1;
";

/// Every timestamp is stored in this one format, so plain string comparison
/// orders them and the ts index works.
const ISO: &str = "'%Y-%m-%dT%H:%M:%fZ'";

pub fn open(path: &Path) -> Result<Connection> {
    let c = Connection::open(path)?;
    init(&c)?;
    Ok(c)
}

fn init(c: &Connection) -> Result<()> {
    c.busy_timeout(Duration::from_secs(5))?;
    // WAL lets the watcher and the proxy write at once. NORMAL sync is safe under
    // WAL: a power cut can lose the last commits, never corrupt the file.
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
    let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        c.execute_batch(&format!("BEGIN; {SCHEMA_V1} COMMIT;"))?;
    }
    Ok(())
}

/// Insert, or keep the larger counts if the key exists: a record seen twice, or
/// one that grew between sightings, is counted once at its final size.
pub fn upsert(c: &Connection, e: &UsageEvent) -> Result<()> {
    let sql = format!(
        "INSERT INTO usage_event (dedupe_key, source, model, session_id, ts, input, output, cache_read, cache_write, reasoning)
         VALUES (?1, ?2, ?3, ?4, coalesce(strftime({ISO}, ?5), strftime({ISO}, 'now')), ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (dedupe_key) DO UPDATE SET
           input = max(input, excluded.input),
           output = max(output, excluded.output),
           cache_read = max(cache_read, excluded.cache_read),
           cache_write = max(cache_write, excluded.cache_write),
           reasoning = max(reasoning, excluded.reasoning)"
    );
    c.prepare_cached(&sql)?.execute(rusqlite::params![
        e.dedupe_key, e.source, e.model, e.session_id, e.ts,
        e.input, e.output, e.cache_read, e.cache_write, e.reasoning,
    ])?;
    Ok(())
}

pub fn load_cursors(c: &Connection) -> Result<HashMap<String, (u64, Option<String>)>> {
    let mut s = c.prepare("SELECT path, byte_offset, state FROM file_cursor")?;
    s.query_map([], |r| Ok((r.get(0)?, (r.get::<_, i64>(1)? as u64, r.get(2)?))))?.collect()
}

pub fn save_cursor(c: &Connection, path: &str, offset: u64, state: Option<&str>) -> Result<()> {
    c.prepare_cached(
        "INSERT INTO file_cursor (path, byte_offset, state) VALUES (?1, ?2, ?3)
         ON CONFLICT (path) DO UPDATE SET byte_offset = excluded.byte_offset, state = excluded.state",
    )?
    .execute(rusqlite::params![path, offset as i64, state])?;
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

impl Totals {
    pub fn total(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub today: Totals,
    pub week: Totals,
    pub all: Totals,
    /// (source, total) for today.
    pub today_by_source: Vec<(String, i64)>,
    /// (model, total) over the last 7 days, largest first, at most 5.
    pub top_models: Vec<(String, i64)>,
    /// XP since the pet was born: cache reads count a tenth, as providers bill them.
    pub pet_xp: i64,
}

/// "Today" starts at local midnight; "week" is today plus the 6 days before.
pub fn stats(c: &Connection) -> Result<Stats> {
    let (today, week): (String, String) = c.query_row(
        &format!(
            "SELECT strftime({ISO}, 'now', 'localtime', 'start of day', 'utc'),
                    strftime({ISO}, 'now', 'localtime', 'start of day', '-6 days', 'utc')"
        ),
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let totals = |since: &str| {
        c.query_row(
            "SELECT coalesce(sum(input), 0), coalesce(sum(output), 0), coalesce(sum(cache_read), 0), coalesce(sum(cache_write), 0)
             FROM usage_event WHERE ts >= ?1",
            [since],
            |r| Ok(Totals { input: r.get(0)?, output: r.get(1)?, cache_read: r.get(2)?, cache_write: r.get(3)? }),
        )
    };
    let grouped = |sql: &str, since: &str| -> Result<Vec<(String, i64)>> {
        c.prepare(sql)?
            .query_map([since], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_else(|| "unknown".into()), r.get(1)?)))?
            .collect()
    };
    Ok(Stats {
        today: totals(&today)?,
        week: totals(&week)?,
        all: totals("")?,
        today_by_source: grouped(
            "SELECT source, sum(input + output + cache_read + cache_write) FROM usage_event WHERE ts >= ?1 GROUP BY source",
            &today,
        )?,
        top_models: grouped(
            "SELECT model, sum(input + output + cache_read + cache_write) AS t FROM usage_event
             WHERE ts >= ?1 GROUP BY model ORDER BY t DESC LIMIT 5",
            &week,
        )?,
        pet_xp: c.query_row(
            "SELECT coalesce(sum(input + output + cache_write) + sum(cache_read) / 10, 0) FROM usage_event
             WHERE ts >= (SELECT born_at FROM pet ORDER BY id LIMIT 1)",
            [],
            |r| r.get(0),
        )?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(key: &str, ts: &str, output: i64) -> UsageEvent {
        UsageEvent {
            dedupe_key: key.into(),
            source: "claude_code",
            model: Some("m1".into()),
            ts: ts.into(),
            input: 10,
            output,
            cache_read: 100,
            ..Default::default()
        }
    }

    #[test]
    fn upsert_keeps_max_and_stats_split_by_day() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        init(&c).unwrap(); // second open must not re-run the schema
        let pets: i64 = c.query_row("SELECT count(*) FROM pet", [], |r| r.get(0)).unwrap();
        assert_eq!(pets, 1);

        let now: String = c.query_row(&format!("SELECT strftime({ISO}, 'now')"), [], |r| r.get(0)).unwrap();
        upsert(&c, &event("a", &now, 5)).unwrap();
        upsert(&c, &event("a", &now, 50)).unwrap(); // same response seen again, grown
        upsert(&c, &event("a", &now, 20)).unwrap(); // duplicate with smaller count
        upsert(&c, &event("old", "2020-01-01T00:00:00Z", 1)).unwrap();
        let mut proxied = event("px", "", 0); // proxy events carry no time: stamped now
        proxied.source = "ollama";
        upsert(&c, &proxied).unwrap();

        let s = stats(&c).unwrap();
        assert_eq!(s.today, Totals { input: 20, output: 50, cache_read: 200, cache_write: 0 });
        assert_eq!(s.week.total(), 270);
        assert_eq!(s.all.total(), 270 + 111);
        assert_eq!(s.today_by_source, vec![("claude_code".to_string(), 160), ("ollama".to_string(), 110)]);
        assert_eq!(s.top_models, vec![("m1".to_string(), 270)]);
        // born at init: both "now" rows count, cache reads at a tenth; the 2020 row doesn't
        assert_eq!(s.pet_xp, (10 + 50) + 10 + (100 + 100) / 10);
    }

    #[test]
    fn cursors_round_trip() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        save_cursor(&c, "p", 10, None).unwrap();
        save_cursor(&c, "p", 20, Some("gpt-5")).unwrap();
        assert_eq!(load_cursors(&c).unwrap()["p"], (20, Some("gpt-5".to_string())));
    }
}
