//! Reports (CSV and self-contained HTML) and the optional weekly summary.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{Local, NaiveDate};
use mediaorg_api::{ProblemKind, ReportFormat, ReportKind};
use mediaorg_core::catalog::Problem;
use mediaorg_core::parser::parse_path;
use mediaorg_core::{Drive, FileKind, FileRecord};

use crate::state::AppState;

/// Weekly summaries kept on disk.
const KEEP_SUMMARIES: usize = 26;
/// Local hour from which the weekly summary may be written.
pub const SUMMARY_HOUR: u32 = 6;

/// One table with a heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub heading: Option<String>,
    pub columns: Vec<&'static str>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub title: String,
    /// Short lines under the title ("Generated …", counts).
    pub summary: Vec<String>,
    pub tables: Vec<Table>,
}

// ----- formatting -----

pub fn human_bytes(n: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

fn local_date(epoch: i64) -> String {
    chrono::DateTime::from_timestamp(epoch, 0)
        .map(|t| t.with_timezone(&Local).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn local_time(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| rfc3339.to_string())
}

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}

fn kind_label(k: ProblemKind) -> &'static str {
    match k {
        ProblemKind::Duplicate => "Duplicate",
        ProblemKind::SplitShow => "Split show",
        ProblemKind::WrongDrive => "Wrong drive",
        ProblemKind::MissingEpisode => "Missing episodes",
        ProblemKind::Naming => "Naming",
        ProblemKind::OrphanSubtitle => "Orphan subtitle",
        ProblemKind::PlexUnmatched => "Not in Plex",
        ProblemKind::PlexMissing => "Missing from disk",
        ProblemKind::GameDuplicate => "Duplicate game",
        ProblemKind::GameBroken => "Broken game entry",
        ProblemKind::OrphanPrefix => "Orphan prefix",
        ProblemKind::RomUnknown => "Unknown ROM",
    }
}

fn file_kind_label(k: FileKind) -> &'static str {
    match k {
        FileKind::Movie => "movie",
        FileKind::Episode => "episode",
        FileKind::Subtitle => "subtitle",
        FileKind::Unknown => "unknown",
    }
}

// ----- rendering -----

/// RFC 4180 CSV of the first table, with a UTF-8 byte order mark so
/// spreadsheet programs read accented titles correctly.
pub fn to_csv(report: &Report) -> String {
    fn field(s: &str) -> String {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    }
    let mut out = String::from("\u{feff}");
    for t in report.tables.iter().take(1) {
        let line = |cells: &mut dyn Iterator<Item = &str>| {
            cells.map(field).collect::<Vec<_>>().join(",") + "\r\n"
        };
        out += &line(&mut t.columns.iter().copied());
        for r in &t.rows {
            out += &line(&mut r.iter().map(String::as_str));
        }
    }
    out
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const NUMERIC: [&str; 7] = [
    "Year", "Season", "Episode", "Size", "Bytes", "Share", "Count",
];

const STYLE: &str = r#"
:root { color-scheme: light dark; --fg:#1f2328; --muted:#656d76; --line:#d0d7de; --head:#f6f8fa; --bg:#fff; }
@media (prefers-color-scheme: dark) { :root { --fg:#e6edf3; --muted:#9198a1; --line:#30363d; --head:#161b22; --bg:#0d1117; } }
body { font: 14px/1.45 system-ui, sans-serif; color: var(--fg); background: var(--bg); margin: 24px; }
h1 { font-size: 22px; margin: 0 0 4px; } h2 { font-size: 17px; margin: 28px 0 8px; }
p.meta { color: var(--muted); margin: 2px 0; }
input { font: inherit; padding: 6px 10px; margin: 16px 0 8px; width: 320px; border: 1px solid var(--line); border-radius: 6px; background: var(--bg); color: var(--fg); }
table { border-collapse: collapse; width: 100%; margin-bottom: 8px; }
th, td { border-bottom: 1px solid var(--line); padding: 5px 8px; text-align: left; vertical-align: top; }
th { background: var(--head); position: sticky; top: 0; cursor: pointer; user-select: none; }
td.n, th.n { text-align: right; white-space: nowrap; }
td.d { white-space: nowrap; }
td.path { font-family: ui-monospace, monospace; font-size: 12px; word-break: break-all; }
p.empty { color: var(--muted); }
"#;

// Filter rows by text; click a header to sort.
const SCRIPT: &str = r#"
const box = document.getElementById('filter');
if (box) box.addEventListener('input', () => {
  const q = box.value.toLowerCase();
  document.querySelectorAll('tbody tr').forEach(r => { r.hidden = !r.textContent.toLowerCase().includes(q); });
});
document.querySelectorAll('th').forEach(th => th.addEventListener('click', () => {
  const table = th.closest('table'), body = table.tBodies[0], i = th.cellIndex;
  const num = th.classList.contains('n'), dir = th.dataset.dir === 'asc' ? -1 : 1;
  th.dataset.dir = dir === 1 ? 'asc' : 'desc';
  const key = r => { const c = r.cells[i]; const v = c.dataset.v ?? c.textContent; return num ? (parseFloat(v) || 0) : v.toLowerCase(); };
  [...body.rows].sort((a, b) => (key(a) > key(b) ? 1 : key(a) < key(b) ? -1 : 0) * dir).forEach(r => body.appendChild(r));
}));
"#;

pub fn to_html(report: &Report) -> String {
    let mut h = String::new();
    let _ = write!(
        h,
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{}</title><style>{STYLE}</style></head><body>\n<h1>{}</h1>\n",
        escape(&report.title),
        escape(&report.title)
    );
    for line in &report.summary {
        let _ = writeln!(h, "<p class=\"meta\">{}</p>", escape(line));
    }
    if report.tables.iter().map(|t| t.rows.len()).sum::<usize>() > 20 {
        h.push_str("<input id=\"filter\" type=\"search\" placeholder=\"Filter rows…\">\n");
    }
    for t in &report.tables {
        if let Some(head) = &t.heading {
            let _ = writeln!(h, "<h2>{}</h2>", escape(head));
        }
        if t.rows.is_empty() {
            h.push_str("<p class=\"empty\">Nothing to report.</p>\n");
            continue;
        }
        let numeric: Vec<bool> = t.columns.iter().map(|c| NUMERIC.contains(c)).collect();
        h.push_str("<table><thead><tr>");
        for (c, &n) in t.columns.iter().zip(&numeric) {
            let _ = write!(
                h,
                "<th{}>{}</th>",
                if n { " class=\"n\"" } else { "" },
                escape(c)
            );
        }
        h.push_str("</tr></thead><tbody>\n");
        for r in &t.rows {
            h.push_str("<tr>");
            for (i, cell) in r.iter().enumerate() {
                let col = t.columns.get(i).copied().unwrap_or("");
                let class = if numeric.get(i) == Some(&true) {
                    " class=\"n\""
                } else if col == "Path" || col == "File" {
                    " class=\"path\""
                } else if col == "Modified" || col == "Found" {
                    " class=\"d\""
                } else {
                    ""
                };
                // "Size" sorts by the byte count in the next column.
                let data = if col == "Size" {
                    r.get(i + 1)
                        .map(|b| format!(" data-v=\"{}\"", escape(b)))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let _ = write!(h, "<td{class}{data}>{}</td>", escape(cell));
            }
            h.push_str("</tr>\n");
        }
        h.push_str("</tbody></table>\n");
    }
    let _ = write!(h, "<script>{SCRIPT}</script>\n</body></html>\n");
    h
}

pub fn render(report: &Report, format: ReportFormat) -> String {
    match format {
        ReportFormat::Csv => to_csv(report),
        ReportFormat::Html => to_html(report),
    }
}

/// `mediaorg-duplicates-2026-12-05.csv`
pub fn file_name(kind: ReportKind, format: ReportFormat) -> String {
    format!(
        "mediaorg-{}-{}.{}",
        kind.as_str().replace('_', "-"),
        Local::now().format("%Y-%m-%d"),
        format.as_str()
    )
}

// ----- building -----

struct Data {
    files: Vec<FileRecord>,
    drives: Vec<Drive>,
    problems: Vec<Problem>,
    names: HashMap<String, String>,
    plex_on: bool,
}

fn load(state: &AppState, include_dismissed: bool) -> Result<Data> {
    let plex_on = state.settings().plex.enabled;
    state.db(|c| {
        let mut names = c.plex_title_names()?;
        names.extend(c.title_names()?); // names from disk win
        Ok(Data {
            plex_on: plex_on && c.plex_counts()?.1 > 0,
            files: c.all_files()?,
            drives: c.drives()?,
            problems: c.problems(None, include_dismissed)?,
            names,
        })
    })
}

fn generated() -> String {
    format!("Generated {}", Local::now().format("%Y-%m-%d %H:%M"))
}

pub fn build_games_inventory(state: &AppState, big_unplayed: bool) -> Result<Report> {
    let games = state.db(|c| c.all_games())?;
    let total_bytes: i64 = games.iter().filter_map(|g| g.size_bytes).sum();
    let one_year_ago = chrono::Utc::now().timestamp() - 365 * 86_400;
    const TWENTY_GB: i64 = 20 * 1024 * 1024 * 1024;

    let mut rows = Vec::new();
    let mut big_rows = Vec::new();
    for g in &games {
        let size_str = g.size_bytes.map(human_bytes).unwrap_or_default();
        let bytes_str = g.size_bytes.map(|b| b.to_string()).unwrap_or_default();
        let sys = g.system.as_deref().unwrap_or("");
        let reg = g.region.as_deref().unwrap_or("");
        let runner = g.runner.as_deref().unwrap_or("");
        let prefix = g.prefix_path.as_deref().unwrap_or("");
        let playtime = g
            .playtime_min
            .map(|m| format!("{m} min"))
            .unwrap_or_default();
        let last_played = g
            .last_played
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        rows.push(vec![
            g.title.clone(),
            g.source.label().to_string(),
            g.kind.as_str().to_string(),
            sys.to_string(),
            reg.to_string(),
            runner.to_string(),
            size_str.clone(),
            bytes_str.clone(),
            playtime,
            last_played.clone(),
            g.install_path.clone(),
            prefix.to_string(),
        ]);

        if big_unplayed
            && g.size_bytes.unwrap_or(0) > TWENTY_GB
            && g.last_played.is_none_or(|ts| ts < one_year_ago)
        {
            big_rows.push(vec![
                g.title.clone(),
                g.source.label().to_string(),
                size_str,
                bytes_str,
                last_played,
                g.install_path.clone(),
            ]);
        }
    }

    let mut tables = vec![Table {
        heading: Some("Games".into()),
        columns: vec![
            "Title",
            "Source",
            "Kind",
            "System",
            "Region",
            "Runner",
            "Size",
            "Bytes",
            "Playtime",
            "Last played",
            "Location",
            "Prefix",
        ],
        rows,
    }];
    if big_unplayed {
        tables.push(Table {
            heading: Some("Large unplayed (> 20 GB, never played or > 1 year)".into()),
            columns: vec!["Title", "Source", "Size", "Bytes", "Last played", "Location"],
            rows: big_rows,
        });
    }

    Ok(Report {
        title: "Games inventory".into(),
        summary: vec![
            generated(),
            format!("{} games · {}", games.len(), human_bytes(total_bytes)),
        ],
        tables,
    })
}

pub fn build(
    state: &AppState,
    kind: ReportKind,
    problem_kind: Option<ProblemKind>,
    include_dismissed: bool,
) -> Result<Report> {
    let data = load(state, include_dismissed)?;
    Ok(match kind.problem_kinds() {
        None if kind == ReportKind::Space => space(state, &data)?,
        None => inventory(state, &data),
        Some(kinds) => {
            let kinds = match (kind, problem_kind) {
                (ReportKind::Problems, Some(k)) => vec![k],
                _ => kinds,
            };
            let title = match (kind, problem_kind) {
                (ReportKind::Problems, Some(k)) => format!("Problems: {}", kind_label(k)),
                _ => kind.title().to_string(),
            };
            problems_report(&data, &kinds, title, include_dismissed)
        }
    })
}

fn inventory(state: &AppState, d: &Data) -> Report {
    let rules = state.rules();
    let labels: HashMap<i64, &Drive> = d.drives.iter().map(|x| (x.id, x)).collect();
    let mut files: Vec<&FileRecord> = d.files.iter().collect();
    files.sort_by(|a, b| {
        (
            a.title.as_deref().unwrap_or("\u{10ffff}"),
            a.season,
            a.episode,
            &a.rel_path,
        )
            .cmp(&(
                b.title.as_deref().unwrap_or("\u{10ffff}"),
                b.season,
                b.episode,
                &b.rel_path,
            ))
    });
    let mut columns = vec![
        "Type", "Title", "Year", "Season", "Episode", "Drive", "Path", "Size", "Bytes", "Modified",
        "Quality",
    ];
    if d.plex_on {
        columns.push("In Plex");
    }
    let total: i64 = files.iter().map(|f| f.size_bytes).sum();
    let rows = files
        .iter()
        .map(|f| {
            let drive = labels.get(&f.drive_id);
            let mut row = vec![
                file_kind_label(f.kind).to_string(),
                f.title.clone().unwrap_or_default(),
                opt(f.year),
                opt(f.season),
                match (f.episode, f.episode_end) {
                    (Some(e), Some(end)) => format!("{e}-{end}"),
                    (e, _) => opt(e),
                },
                drive.map(|x| x.label.clone()).unwrap_or_default(),
                drive
                    .map(|x| x.abs_path(&f.rel_path))
                    .unwrap_or_else(|| f.rel_path.clone()),
                human_bytes(f.size_bytes),
                f.size_bytes.to_string(),
                local_date(f.mtime),
                parse_path(&f.rel_path, &rules).quality.unwrap_or_default(),
            ];
            if d.plex_on {
                let video = matches!(f.kind, FileKind::Movie | FileKind::Episode);
                row.push(
                    match (video, f.plex_rating_key.is_some()) {
                        (false, _) => "",
                        (true, true) => "yes",
                        (true, false) => "no",
                    }
                    .into(),
                );
            }
            row
        })
        .collect();
    Report {
        title: ReportKind::Inventory.title().into(),
        summary: vec![
            generated(),
            format!(
                "{} files, {} on {} drives",
                files.len(),
                human_bytes(total),
                d.drives.len()
            ),
        ],
        tables: vec![Table {
            heading: None,
            columns,
            rows,
        }],
    }
}

/// One row per file involved in each problem (a problem with no files, like
/// missing episodes, gets one row).
fn problem_rows(d: &Data, problems: &[&Problem], with_status: bool) -> Vec<Vec<String>> {
    let by_id: HashMap<i64, &FileRecord> = d.files.iter().map(|f| (f.id, f)).collect();
    let drives: HashMap<i64, &Drive> = d.drives.iter().map(|x| (x.id, x)).collect();
    let mut rows = Vec::new();
    for p in problems {
        let title = p
            .title_id
            .as_ref()
            .and_then(|id| d.names.get(id).cloned())
            .unwrap_or_default();
        let base = |drive: String, path: String, size: Option<i64>| {
            let mut r = vec![
                kind_label(p.kind).to_string(),
                title.clone(),
                p.detail.clone(),
                drive,
                path,
                size.map(human_bytes).unwrap_or_default(),
                opt(size),
                local_time(&p.created),
            ];
            if with_status {
                r.push(if p.dismissed { "dismissed" } else { "open" }.into());
            }
            r
        };
        let files: Vec<&FileRecord> = p
            .file_ids
            .iter()
            .filter_map(|id| by_id.get(id).copied())
            .collect();
        if files.is_empty() {
            rows.push(base(String::new(), String::new(), None));
        }
        for f in files {
            let drive = drives.get(&f.drive_id);
            rows.push(base(
                drive.map(|x| x.label.clone()).unwrap_or_default(),
                drive
                    .map(|x| x.abs_path(&f.rel_path))
                    .unwrap_or_else(|| f.rel_path.clone()),
                Some(f.size_bytes),
            ));
        }
    }
    rows
}

fn problem_columns(with_status: bool) -> Vec<&'static str> {
    let mut c = vec![
        "Problem", "Title", "Detail", "Drive", "File", "Size", "Bytes", "Found",
    ];
    if with_status {
        c.push("Status");
    }
    c
}

fn problems_report(d: &Data, kinds: &[ProblemKind], title: String, with_status: bool) -> Report {
    let mut problems: Vec<&Problem> = d
        .problems
        .iter()
        .filter(|p| kinds.is_empty() || kinds.contains(&p.kind))
        .collect();
    problems.sort_by_key(|p| {
        (
            ProblemKind::ALL.iter().position(|k| *k == p.kind),
            p.title_id
                .as_ref()
                .and_then(|id| d.names.get(id))
                .map(|s| s.to_lowercase()),
            p.id,
        )
    });
    let mut counts: BTreeMap<usize, (ProblemKind, usize)> = BTreeMap::new();
    for p in &problems {
        let pos = ProblemKind::ALL
            .iter()
            .position(|k| *k == p.kind)
            .unwrap_or(99);
        counts.entry(pos).or_insert((p.kind, 0)).1 += 1;
    }
    let mut summary = vec![generated()];
    summary.push(if problems.is_empty() {
        "No problems.".into()
    } else {
        counts
            .values()
            .map(|(k, n)| format!("{}: {n}", kind_label(*k)))
            .collect::<Vec<_>>()
            .join(" · ")
    });
    Report {
        title,
        summary,
        tables: vec![Table {
            heading: None,
            columns: problem_columns(with_status),
            rows: problem_rows(d, &problems, with_status),
        }],
    }
}

fn space(state: &AppState, d: &Data) -> Result<Report> {
    let mut rows = Vec::new();
    for drive in &d.drives {
        let u = state.db(|c| c.drive_usage(drive.id))?;
        let used = u.movie_bytes + u.tv_bytes + u.other_bytes;
        let scale = drive.total_bytes.unwrap_or(used).max(1);
        let share = |b: i64| format!("{:.1}%", b as f64 * 100.0 / scale as f64);
        let mut push = |item: String, bytes: i64| {
            rows.push(vec![
                drive.label.clone(),
                item,
                human_bytes(bytes),
                bytes.to_string(),
                share(bytes),
            ]);
        };
        if u.movie_bytes > 0 {
            push(format!("Movies ({})", u.movie_count), u.movie_bytes);
        }
        for s in &u.shows {
            push(format!("TV: {}", s.title), s.bytes);
        }
        if u.other_bytes > 0 {
            push("Other files".into(), u.other_bytes);
        }
        // Space used by anything the catalog doesn't count (other folders, system files).
        if let (Some(total), Some(free)) = (drive.total_bytes, drive.free_bytes) {
            let other = total - free - used;
            if other > 0 {
                push("Other data (not catalogued)".into(), other);
            }
        }
        if let Some(free) = drive.free_bytes {
            push("Free".into(), free);
        }
    }
    let mut summary = vec![generated()];
    for drive in &d.drives {
        summary.push(match (drive.total_bytes, drive.free_bytes) {
            (Some(t), Some(f)) => format!(
                "{}: {} of {} used, {} free{}",
                drive.label,
                human_bytes(t - f),
                human_bytes(t),
                human_bytes(f),
                if drive.mounted { "" } else { " (not mounted)" }
            ),
            _ => format!("{}: size unknown", drive.label),
        });
    }
    Ok(Report {
        title: ReportKind::Space.title().into(),
        summary,
        tables: vec![Table {
            heading: None,
            columns: vec!["Drive", "Item", "Size", "Bytes", "Share"],
            rows,
        }],
    })
}

// ----- weekly summary -----

pub fn reports_dir(state: &AppState) -> PathBuf {
    state.data_dir().join("reports")
}

/// Dates of the summaries on disk, newest first.
fn summaries(dir: &Path) -> Vec<(NaiveDate, PathBuf)> {
    let mut out: Vec<(NaiveDate, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let date = name.strip_prefix("summary-")?.strip_suffix(".html")?;
            Some((NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?, e.path()))
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    out
}

/// Write `summary-<date>.html` if the last one is a week old or more.
/// Returns the path written, if any.
pub fn weekly_summary_if_due(state: &AppState, today: NaiveDate) -> Result<Option<PathBuf>> {
    let dir = reports_dir(state);
    if let Some((last, _)) = summaries(&dir).first()
        && (today - *last).num_days() < 7
    {
        return Ok(None);
    }
    let report = weekly_summary(state, today)?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(format!("summary-{}.html", today.format("%Y-%m-%d")));
    std::fs::write(&path, to_html(&report))
        .with_context(|| format!("writing {}", path.display()))?;
    for (_, old) in summaries(&dir).into_iter().skip(KEEP_SUMMARIES) {
        let _ = std::fs::remove_file(old);
    }
    state.log(
        "report",
        &format!("weekly summary written to {}", path.display()),
    );
    Ok(Some(path))
}

pub fn weekly_summary(state: &AppState, today: NaiveDate) -> Result<Report> {
    let d = load(state, false)?;
    let (movies, shows) = state.db(|c| c.title_counts())?;
    let week_ago = (chrono::Utc::now() - chrono::Duration::days(7))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let total: i64 = d.files.iter().map(|f| f.size_bytes).sum();

    let drives = Table {
        heading: Some("Drives".into()),
        columns: vec!["Drive", "Item", "Size", "Bytes", "Share"],
        rows: d
            .drives
            .iter()
            .map(|x| {
                let used = match (x.total_bytes, x.free_bytes) {
                    (Some(t), Some(f)) => t - f,
                    _ => 0,
                };
                vec![
                    x.label.clone(),
                    if x.mounted {
                        "used"
                    } else {
                        "used (not mounted)"
                    }
                    .into(),
                    human_bytes(used),
                    used.to_string(),
                    x.total_bytes
                        .map(|t| format!("{:.1}%", used as f64 * 100.0 / t.max(1) as f64))
                        .unwrap_or_default(),
                ]
            })
            .collect(),
    };

    let mut counts: Vec<(ProblemKind, usize)> = ProblemKind::ALL
        .iter()
        .map(|k| (*k, d.problems.iter().filter(|p| p.kind == *k).count()))
        .filter(|(_, n)| *n > 0)
        .collect();
    counts.sort_by_key(|(k, _)| ProblemKind::ALL.iter().position(|x| x == k));
    let open = Table {
        heading: Some("Open problems".into()),
        columns: vec!["Problem", "Count"],
        rows: counts
            .iter()
            .map(|(k, n)| vec![kind_label(*k).to_string(), n.to_string()])
            .collect(),
    };

    let new: Vec<&Problem> = d
        .problems
        .iter()
        .filter(|p| p.created >= week_ago)
        .collect();
    let new_table = Table {
        heading: Some(format!("New this week ({})", new.len())),
        columns: problem_columns(false),
        rows: problem_rows(&d, &new, false),
    };

    Ok(Report {
        title: format!(
            "Media Organizer weekly summary, {}",
            today.format("%Y-%m-%d")
        ),
        summary: vec![
            generated(),
            format!(
                "{movies} movies, {shows} shows, {} files, {}",
                d.files.len(),
                human_bytes(total)
            ),
            format!(
                "{} open problems, {} new this week",
                d.problems.len(),
                new.len()
            ),
        ],
        tables: vec![drives, open, new_table],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Report {
        Report {
            title: "T <1>".into(),
            summary: vec!["s".into()],
            tables: vec![Table {
                heading: None,
                columns: vec!["Title", "Size", "Bytes"],
                rows: vec![
                    vec![
                        "Amélie, \"the\" film".into(),
                        "1.0 KB".into(),
                        "1000".into(),
                    ],
                    vec!["<b>x</b>".into(), "5 B".into(), "5".into()],
                ],
            }],
        }
    }

    #[test]
    fn csv_quotes_and_bom() {
        let csv = to_csv(&sample());
        assert!(csv.starts_with('\u{feff}'));
        let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(lines[0], "Title,Size,Bytes");
        assert_eq!(lines[1], "\"Amélie, \"\"the\"\" film\",1.0 KB,1000");
        assert_eq!(lines[2], "<b>x</b>,5 B,5");
    }

    #[test]
    fn html_escapes_and_sorts_size_by_bytes() {
        let html = to_html(&sample());
        assert!(html.contains("<title>T &lt;1&gt;</title>"));
        assert!(html.contains("&lt;b&gt;x&lt;/b&gt;"));
        assert!(!html.contains("<b>x</b>"));
        assert!(html.contains("<td class=\"n\" data-v=\"1000\">1.0 KB</td>"));
    }

    #[test]
    fn bytes() {
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(1_500), "1.5 KB");
        assert_eq!(human_bytes(4_000_000_000_000), "4.0 TB");
    }
}
