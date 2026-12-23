use std::convert::AsRef;
use std::fs::{self, create_dir_all};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::filter::{Action, ActionFuncPair, Filter, FilterItem, parse_rule_text_with_diagnostics};
use super::v2::{self, Compiled, Diagnostic, Program};
use crate::wm_trace;

/// Header of a compiled version 2 sheet, followed by the revision of the layout behind it.
/// Compiled version 1 sheets are bare rule lists and begin with a small count instead.
const BINARY_MAGIC: &[u8; 4] = b"WMI2";
const BINARY_REVISION: u16 = 1;

/// The rules of one sheet, in the language version it is written in.
#[derive(Debug, PartialEq)]
pub enum Sheet {
    V1(Vec<FilterItem>),
    V2(Program),
}

/// A version 2 sheet as JSON.
#[derive(Serialize)]
struct JsonSheet<'a> {
    version: i64,
    program: &'a Program,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SheetFormat {
    #[serde(rename = "invalid")]
    Invalid,
    #[serde(rename = "rule")]
    Plain,
    #[serde(rename = "json")]
    Json,
    #[serde(rename = "bin")]
    Binary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetDecodeError {
    pub errors: Vec<String>,
}

impl std::fmt::Display for SheetDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.errors.join("; "))
    }
}

impl std::error::Error for SheetDecodeError {}

impl SheetDecodeError {
    fn new<S: Into<String>>(message: S) -> Self {
        Self {
            errors: vec![message.into()],
        }
    }
}

impl From<Vec<Diagnostic>> for SheetDecodeError {
    fn from(diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            errors: diagnostics.iter().map(Diagnostic::to_string).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct SheetSummary {
    pub rule_count: usize,
    pub pin_rule_count: usize,
    pub filter_rule_count: usize,
    /// Only for version 2 sheets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic: Option<SemanticSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct SemanticSummary {
    pub version: i64,
    pub decision_count: usize,
    /// Decisions and event questions that may need a model.
    pub question_count: usize,
    pub event_block_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetFileReport {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<SheetFormat>,
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin_rule_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_rule_count: Option<usize>,
    #[serde(flatten)]
    pub semantic: Option<SemanticSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

impl SheetFileReport {
    fn valid(path: &Path, format: SheetFormat, summary: SheetSummary) -> Self {
        Self {
            path: display_path(path),
            format: Some(format),
            valid: true,
            rule_count: Some(summary.rule_count),
            pin_rule_count: Some(summary.pin_rule_count),
            filter_rule_count: Some(summary.filter_rule_count),
            semantic: summary.semantic,
            errors: Vec::new(),
        }
    }

    fn invalid(path: &Path, format: Option<SheetFormat>, errors: Vec<String>) -> Self {
        Self {
            path: display_path(path),
            format,
            valid: false,
            rule_count: None,
            pin_rule_count: None,
            filter_rule_count: None,
            semantic: None,
            errors,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetVerificationReport {
    pub target: String,
    pub recursive: bool,
    pub sheets_found: usize,
    pub valid_sheets: usize,
    pub invalid_sheets: usize,
    pub all_valid: bool,
    pub files: Vec<SheetFileReport>,
    pub errors: Vec<String>,
}

impl SheetVerificationReport {
    fn new(target: &Path) -> Self {
        Self {
            target: display_path(target),
            recursive: true,
            sheets_found: 0,
            valid_sheets: 0,
            invalid_sheets: 0,
            all_valid: false,
            files: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn finalize(mut self) -> Self {
        self.sheets_found = self.files.len();
        self.valid_sheets = self.files.iter().filter(|file| file.valid).count();
        self.invalid_sheets = self.files.iter().filter(|file| !file.valid).count();
        self.all_valid =
            self.errors.is_empty() && self.invalid_sheets == 0 && self.sheets_found > 0;
        self
    }

    pub fn has_failures(&self) -> bool {
        !self.all_valid
    }
}

fn display_path(path: &Path) -> String {
    path.display().to_string()
}

fn unsupported_format_message(path: &Path) -> String {
    format!(
        "unsupported sheet format for {}; expected .rule, .json, or .bin",
        display_path(path)
    )
}

pub fn detect_sheet_format<P: AsRef<Path>>(path: P) -> Option<SheetFormat> {
    match path
        .as_ref()
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
    {
        Some(ext) if ext == "rule" => Some(SheetFormat::Plain),
        Some(ext) if ext == "json" => Some(SheetFormat::Json),
        Some(ext) if ext == "bin" => Some(SheetFormat::Binary),
        _ => None,
    }
}

fn decode_plain_sheet(data: &str) -> Result<Vec<FilterItem>, SheetDecodeError> {
    parse_rule_text_with_diagnostics(data).map_err(|errors| SheetDecodeError { errors })
}

fn decode_text_sheet(
    data: &[u8],
    format: SheetFormat,
) -> Result<Vec<FilterItem>, SheetDecodeError> {
    let content = std::str::from_utf8(data)
        .map_err(|err| SheetDecodeError::new(format!("sheet data is not valid UTF-8: {}", err)))?;

    match format {
        SheetFormat::Plain => decode_plain_sheet(content),
        SheetFormat::Json => serde_json::from_str::<Vec<FilterItem>>(content)
            .map_err(|err| SheetDecodeError::new(format!("failed to parse json sheet: {}", err))),
        SheetFormat::Binary | SheetFormat::Invalid => Err(SheetDecodeError::new(
            "text decoding is not supported for this sheet format",
        )),
    }
}

fn decode_sheet_bytes(
    data: &[u8],
    format: SheetFormat,
) -> Result<Vec<FilterItem>, SheetDecodeError> {
    match decode_any(data, format)? {
        Sheet::V1(items) => Ok(items),
        Sheet::V2(_) => Err(SheetDecodeError::new(
            "these are version 2 rules, which this version 1 filter cannot evaluate",
        )),
    }
}

/// Decode a sheet of either version and check that it can run. A format says which
/// version it holds before anything is parsed as rules, and unknown versions are errors.
fn decode_any(data: &[u8], format: SheetFormat) -> Result<Sheet, SheetDecodeError> {
    let program = match format {
        SheetFormat::Plain => {
            let text = std::str::from_utf8(data).unwrap_or_default();
            if v2::declares_version(text.trim_start_matches('\u{feff}')) {
                Some(v2::parse(text)?)
            } else {
                None
            }
        }
        SheetFormat::Json => decode_json_program(data)?,
        SheetFormat::Binary => decode_binary_program(data)?,
        SheetFormat::Invalid => None,
    };
    if let Some(program) = program {
        v2::compile(&program)?;
        return Ok(Sheet::V2(program));
    }

    let items = match format {
        SheetFormat::Plain | SheetFormat::Json => decode_text_sheet(data, format)?,
        SheetFormat::Binary => bincode::deserialize::<Vec<FilterItem>>(data).map_err(|err| {
            SheetDecodeError::new(format!("failed to parse binary sheet: {}", err))
        })?,
        SheetFormat::Invalid => return Err(SheetDecodeError::new("invalid sheet format")),
    };
    // JSON and binary sheets skip the parser, so check what it would have checked.
    for item in &items {
        item.rule.validate().map_err(SheetDecodeError::new)?;
    }
    Ok(Sheet::V1(items))
}

/// `None` for a bare list, which is a version 1 sheet.
fn decode_json_program(data: &[u8]) -> Result<Option<Program>, SheetDecodeError> {
    let failed = |err: serde_json::Error| {
        SheetDecodeError::new(format!("failed to parse json sheet: {err}"))
    };
    if data.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Ok(None);
    }
    let mut sheet: serde_json::Value = serde_json::from_slice(data).map_err(failed)?;
    match &sheet["version"] {
        version if version.as_i64() == Some(v2::parser::VERSION) => {
            serde_json::from_value(sheet["program"].take())
                .map(Some)
                .map_err(failed)
        }
        serde_json::Value::Null => Err(SheetDecodeError::new("this json sheet has no version")),
        version => Err(SheetDecodeError::new(format!(
            "sheet version {version} is not supported"
        ))),
    }
}

/// `None` for data without a header, which is a version 1 sheet.
fn decode_binary_program(data: &[u8]) -> Result<Option<Program>, SheetDecodeError> {
    if !data.starts_with(b"WMI") {
        return Ok(None);
    }
    let unsupported = || SheetDecodeError::new("this binary sheet has an unsupported version");
    let rest = data.strip_prefix(BINARY_MAGIC).ok_or_else(unsupported)?;
    let (revision, body) = rest.split_first_chunk().ok_or_else(unsupported)?;
    if u16::from_le_bytes(*revision) != BINARY_REVISION {
        return Err(unsupported());
    }
    bincode::deserialize(body)
        .map(Some)
        .map_err(|err| SheetDecodeError::new(format!("failed to parse binary sheet: {err}")))
}

fn encode_program(program: &Program, format: SheetFormat) -> Result<Vec<u8>, SheetDecodeError> {
    let failed = |err: String| SheetDecodeError::new(err);
    if format == SheetFormat::Json {
        let version = v2::parser::VERSION;
        let sheet = JsonSheet { version, program };
        return serde_json::to_vec_pretty(&sheet).map_err(|err| failed(err.to_string()));
    }
    let mut bytes = BINARY_MAGIC.to_vec();
    bytes.extend(BINARY_REVISION.to_le_bytes());
    let body = bincode::serialize(program).map_err(|err| failed(err.to_string()))?;
    bytes.extend(body);
    Ok(bytes)
}

/// Read a sheet of either version.
pub fn read_sheet<P: AsRef<Path>>(path: P) -> Result<Sheet, SheetDecodeError> {
    let path = path.as_ref();
    let format = detect_sheet_format(path)
        .ok_or_else(|| SheetDecodeError::new(unsupported_format_message(path)))?;

    let bytes = fs::read(path).map_err(|err| {
        SheetDecodeError::new(format!("failed to read {}: {}", display_path(path), err))
    })?;
    decode_any(&bytes, format)
}

/// Read a version 1 sheet.
pub fn decode_sheet<P: AsRef<Path>>(path: P) -> Result<Vec<FilterItem>, SheetDecodeError> {
    match read_sheet(path)? {
        Sheet::V1(items) => Ok(items),
        Sheet::V2(_) => Err(SheetDecodeError::new("this is a version 2 sheet")),
    }
}

pub fn summarize_text(text: &str) -> Result<SheetSummary, SheetDecodeError> {
    decode_any(text.as_bytes(), SheetFormat::Plain).map(|sheet| summarize_sheet(&sheet))
}

pub fn summarize_sheet(sheet: &Sheet) -> SheetSummary {
    use v2::ast::{Action, Item, LetValue, Stmt};
    fn questions(body: &[Stmt]) -> usize {
        body.iter()
            .map(|stmt| match stmt {
                Stmt::Let {
                    value: LetValue::Query(_),
                    ..
                } => 1,
                Stmt::When { body, .. } => questions(body),
                _ => 0,
            })
            .sum()
    }
    let program = match sheet {
        Sheet::V1(items) => return summarize_items(items),
        Sheet::V2(program) => program,
    };
    let mut summary = SheetSummary::default();
    let mut semantic = SemanticSummary {
        version: v2::parser::VERSION,
        ..Default::default()
    };
    for item in &program.items {
        match item {
            Item::Enum(_) => {}
            Item::Decision(decision) => {
                semantic.decision_count += 1;
                semantic.question_count += usize::from(decision.otherwise.is_some());
            }
            Item::Rule(rule) => {
                summary.rule_count += 1;
                match rule.action {
                    Action::Pin(_) => summary.pin_rule_count += 1,
                    Action::Filter => summary.filter_rule_count += 1,
                    _ => {}
                }
            }
            Item::On(block) => {
                semantic.event_block_count += 1;
                semantic.question_count += questions(&block.body);
            }
        }
    }
    summary.semantic = Some(semantic);
    summary
}

/// The rules of a session, as a recording keeps them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedRules {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub version1: Vec<FilterItem>,
    /// Their source, brought into the usual form and without comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version2: Option<String>,
}

/// Everything the user asked to apply, whatever version it is written in. Version 1 rules
/// keep working next to version 2 ones: a window has to pass both.
#[derive(Default)]
pub struct RuleSet {
    pub legacy: Filter,
    programs: Vec<Program>,
}

impl RuleSet {
    pub fn add_text(&mut self, text: &str) -> Result<(), SheetDecodeError> {
        let sheet = decode_any(text.as_bytes(), SheetFormat::Plain)?;
        self.add(sheet);
        Ok(())
    }

    pub fn add_file<P: AsRef<Path>>(&mut self, path: P) -> Result<(), SheetDecodeError> {
        let sheet = read_sheet(path)?;
        self.add(sheet);
        Ok(())
    }

    pub fn add(&mut self, sheet: Sheet) {
        match sheet {
            Sheet::V1(items) => {
                self.legacy.extend_with_items(items);
            }
            Sheet::V2(program) => self.programs.push(program),
        }
    }

    pub fn is_semantic(&self) -> bool {
        !self.programs.is_empty()
    }

    pub fn save(&self) -> SavedRules {
        let version1 = self.legacy.rules.iter().map(|rule| FilterItem {
            action: rule.action,
            rule: rule.rule.clone(),
        });
        let program = v2::merge(self.programs.iter().cloned());
        SavedRules {
            version1: version1.collect(),
            version2: self.is_semantic().then(|| program.to_string()),
        }
    }

    pub fn restore(saved: &SavedRules) -> Result<Self, SheetDecodeError> {
        let mut rules = Self::default();
        rules.add(Sheet::V1(saved.version1.clone()));
        if let Some(text) = &saved.version2 {
            rules.add_text(text)?;
        }
        Ok(rules)
    }

    /// The version 2 rules as one program.
    pub fn compile(&self) -> Result<(Program, Compiled), SheetDecodeError> {
        let program = v2::merge(self.programs.iter().cloned());
        let compiled = v2::compile(&program)?;
        Ok((program, compiled))
    }
}

pub fn summarize_items(items: &[FilterItem]) -> SheetSummary {
    SheetSummary {
        rule_count: items.len(),
        pin_rule_count: items
            .iter()
            .filter(|item| item.action == Action::Pin)
            .count(),
        filter_rule_count: items
            .iter()
            .filter(|item| item.action == Action::FilterOut)
            .count(),
        semantic: None,
    }
}

fn collect_sheet_paths(root: &Path, collected: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
    let mut entries = match fs::read_dir(root) {
        Ok(entries) => entries.filter_map(Result::ok).collect::<Vec<_>>(),
        Err(err) => {
            errors.push(format!(
                "failed to read directory {}: {}",
                display_path(root),
                err
            ));
            return;
        }
    };
    entries.sort_by_key(|entry| entry.path());

    for entry in entries {
        let path = entry.path();
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(err) => {
                errors.push(format!(
                    "failed to inspect {}: {}",
                    display_path(&path),
                    err
                ));
                continue;
            }
        };

        let file_type = metadata.file_type();
        if file_type.is_symlink() && path.is_dir() {
            continue;
        }

        if path.is_dir() {
            collect_sheet_paths(&path, collected, errors);
            continue;
        }

        if detect_sheet_format(&path).is_some() {
            collected.push(path);
        }
    }
}

pub fn verify_target<P: AsRef<Path>>(path: P) -> SheetVerificationReport {
    let path = path.as_ref();
    let mut report = SheetVerificationReport::new(path);

    if !path.exists() {
        report
            .errors
            .push(format!("target does not exist: {}", display_path(path)));
        return report.finalize();
    }

    if path.is_file() {
        let Some(format) = detect_sheet_format(path) else {
            report.errors.push(unsupported_format_message(path));
            return report.finalize();
        };

        match read_sheet(path) {
            Ok(sheet) => {
                report.files.push(SheetFileReport::valid(
                    path,
                    format,
                    summarize_sheet(&sheet),
                ));
            }
            Err(err) => {
                report
                    .files
                    .push(SheetFileReport::invalid(path, Some(format), err.errors));
            }
        }

        return report.finalize();
    }

    if !path.is_dir() {
        report.errors.push(format!(
            "target is not a file or directory: {}",
            display_path(path)
        ));
        return report.finalize();
    }

    let mut candidates = Vec::new();
    collect_sheet_paths(path, &mut candidates, &mut report.errors);

    if candidates.is_empty() {
        report.errors.push(format!(
            "no supported sheet files found under {}",
            display_path(path)
        ));
        return report.finalize();
    }

    for candidate in candidates {
        let format = detect_sheet_format(&candidate);
        match read_sheet(&candidate) {
            Ok(sheet) => {
                report.files.push(SheetFileReport::valid(
                    &candidate,
                    format.unwrap_or(SheetFormat::Invalid),
                    summarize_sheet(&sheet),
                ));
            }
            Err(err) => {
                report
                    .files
                    .push(SheetFileReport::invalid(&candidate, format, err.errors));
            }
        }
    }

    report.finalize()
}

pub fn render_plain_summary(report: &SheetVerificationReport) -> String {
    let mut lines = vec![format!(
        "verified {} sheet(s): {} valid, {} invalid",
        report.sheets_found, report.valid_sheets, report.invalid_sheets
    )];

    for error in &report.errors {
        lines.push(format!("error: {}", error));
    }

    for file in report.files.iter().filter(|file| !file.valid) {
        if let Some(first_error) = file.errors.first() {
            lines.push(format!("invalid {}: {}", file.path, first_error));
        } else {
            lines.push(format!("invalid {}", file.path));
        }
    }

    lines.join("\n")
}

pub fn render_plain_detail(report: &SheetVerificationReport) -> String {
    let mut lines = vec![format!(
        "verified {} sheet(s): {} valid, {} invalid",
        report.sheets_found, report.valid_sheets, report.invalid_sheets
    )];

    for error in &report.errors {
        lines.push(format!("error: {}", error));
    }

    for file in &report.files {
        lines.push(String::new());
        lines.push(format!("path: {}", file.path));
        lines.push(format!(
            "status: {}",
            if file.valid { "valid" } else { "invalid" }
        ));
        lines.push(format!(
            "format: {}",
            match file.format {
                Some(format) =>
                    serde_json::to_string(&format).unwrap_or_else(|_| "\"unknown\"".to_string()),
                None => "\"unknown\"".to_string(),
            }
            .trim_matches('"')
        ));

        if file.valid {
            lines.push(format!("rule_count: {}", file.rule_count.unwrap_or(0)));
            lines.push(format!(
                "pin_rule_count: {}",
                file.pin_rule_count.unwrap_or(0)
            ));
            lines.push(format!(
                "filter_rule_count: {}",
                file.filter_rule_count.unwrap_or(0)
            ));
            if let Some(semantic) = file.semantic {
                lines.push(format!("version: {}", semantic.version));
                lines.push(format!("decision_count: {}", semantic.decision_count));
                lines.push(format!("question_count: {}", semantic.question_count));
                lines.push(format!("event_block_count: {}", semantic.event_block_count));
            }
        } else if file.errors.is_empty() {
            lines.push("errors: none".to_string());
        } else {
            lines.push("errors:".to_string());
            for error in &file.errors {
                lines.push(format!("  - {}", error));
            }
        }
    }

    lines.join("\n")
}

impl Filter {
    fn extend_with_items(&mut self, items: Vec<FilterItem>) -> &mut Self {
        wm_trace!("extend_with_items {:?}", items);
        let mut rules = items
            .into_iter()
            .map(|item| {
                let func = item.rule.gen_closure();
                ActionFuncPair {
                    action: item.action,
                    rule: item.rule,
                    func,
                }
            })
            .collect();
        self.rules.append(&mut rules);
        self
    }

    /// Extend filter with rules from `data` which can belong to any kind of `SheetFormat`.
    /// Nothing is added when any rule is invalid.
    pub fn extend_with<B: AsRef<[u8]>>(
        &mut self,
        data: B,
        format: SheetFormat,
    ) -> Result<&mut Self, SheetDecodeError> {
        let items = decode_sheet_bytes(data.as_ref(), format)?;
        Ok(self.extend_with_items(items))
    }

    /// Load sheets from disk at `path`
    /// sheet may be in any of three forms: unparsed form with ext .rule,
    /// two serialized forms: .json and .bin
    pub fn load_sheet<P: AsRef<Path>>(&mut self, path: P) -> Result<&mut Self, SheetDecodeError> {
        let items = decode_sheet(path)?;
        Ok(self.extend_with_items(items))
    }

    /// Compile rule from disk file into json or bincode format
    pub fn compile<S: AsRef<Path>, P: AsRef<Path>>(
        rule: S,
        out: P,
    ) -> Result<(), SheetDecodeError> {
        let rule = rule.as_ref();
        let out = out.as_ref();
        wm_trace!("compile {:?} to {:?}", rule, out);

        let output_format = detect_sheet_format(out)
            .filter(|format| *format != SheetFormat::Plain)
            .ok_or_else(|| {
                SheetDecodeError::new(format!(
                    "cannot compile to {}; expected .json or .bin",
                    display_path(out)
                ))
            })?;
        // Any other extension is read as rule text.
        let input_format = detect_sheet_format(rule).unwrap_or(SheetFormat::Plain);
        let data = fs::read(rule).map_err(|err| {
            SheetDecodeError::new(format!("failed to read {}: {}", display_path(rule), err))
        })?;
        let bytes =
            match (decode_any(&data, input_format)?, output_format) {
                (Sheet::V2(program), format) => encode_program(&program, format)?,
                (Sheet::V1(items), SheetFormat::Json) => serde_json::to_vec(&items)
                    .map_err(|err| SheetDecodeError::new(err.to_string()))?,
                (Sheet::V1(items), _) => bincode::serialize(&items)
                    .map_err(|err| SheetDecodeError::new(err.to_string()))?,
            };

        let write = || {
            if let Some(dir) = out.parent().filter(|dir| !dir.as_os_str().is_empty()) {
                create_dir_all(dir)?;
            }
            fs::write(out, bytes)
        };
        write().map_err(|err| {
            SheetDecodeError::new(format!("failed to write {}: {}", display_path(out), err))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_detect_sheet_format() {
        assert_eq!(detect_sheet_format("rules.rule"), Some(SheetFormat::Plain));
        assert_eq!(detect_sheet_format("rules.json"), Some(SheetFormat::Json));
        assert_eq!(detect_sheet_format("rules.bin"), Some(SheetFormat::Binary));
        assert_eq!(detect_sheet_format("rules.txt"), None);
    }

    #[test]
    fn test_extend_with_binary_data() {
        let items = vec![FilterItem {
            action: Action::Pin,
            rule: super::super::filter::FilterRule::ClientsOnly,
        }];
        let encoded = bincode::serialize(&items).unwrap();

        let mut filter = Filter::new();
        filter.extend_with(&encoded, SheetFormat::Binary).unwrap();

        assert_eq!(filter.rule_count(), 1);
        assert_eq!(filter.pinned_rule_count(), 1);
    }

    #[test]
    fn test_verify_target_reports_recursive_mixed_results() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();

        fs::write(root.join("good.rule"), "name = demo: pin").unwrap();
        fs::write(nested.join("bad.rule"), "attrs.map_state = broken").unwrap();
        fs::write(root.join("ignore.txt"), "ignored").unwrap();

        let report = verify_target(root);

        assert_eq!(report.sheets_found, 2);
        assert_eq!(report.valid_sheets, 1);
        assert_eq!(report.invalid_sheets, 1);
        assert!(!report.all_valid);
        assert_eq!(report.files[0].path, display_path(&root.join("good.rule")));
        assert_eq!(report.files[1].path, display_path(&nested.join("bad.rule")));
    }

    #[cfg(unix)]
    #[test]
    fn test_verify_target_skips_symlink_directories() {
        use std::os::unix::fs::symlink;

        let dir = tempdir().unwrap();
        let root = dir.path();
        let actual = root.join("actual");
        fs::create_dir_all(&actual).unwrap();
        fs::write(actual.join("inside.rule"), "name = demo").unwrap();
        symlink(&actual, root.join("linked")).unwrap();

        let report = verify_target(root);

        assert_eq!(report.sheets_found, 1);
        assert_eq!(
            report.files[0].path,
            display_path(&actual.join("inside.rule"))
        );
    }
}
