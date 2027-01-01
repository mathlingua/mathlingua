use crate::backend::config::{CONFIG_FILE, validate_config_file};
use crate::backend::semantic::{
    CollectionTypeInfo, DocumentTypeInfo, check_documents_collecting_all_type_info_with_options,
    check_documents_collecting_type_info_filtered,
};
use crate::backend::view::{
    CollectionView, SingleFileViewUpdate, build_collection_view_with_cached_proto_groups,
    build_lightweight_collection_index, build_single_file_view_with_cached_proto_groups,
};
use crate::events::{Event, EventLocation, EventLog};
use crate::frontend::{
    ParsedSourceFile, ProtoArgument, ProtoGroup, ProtoParser, ProtoSection, SourceFileViewMetadata,
    TopLevelItem, parse_source_file, parse_source_file_from_proto, top_level_group_id,
};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) const CONTENT_DIR: &str = "content";

/// Optional per-directory section introduction. When a directory contains this
/// file it is not a navigable page (it is never listed in `toc`); instead its
/// rendered contents are shown on that directory's section page, beneath the
/// directory title.
pub(crate) const PREFACE_FILE: &str = "_preface_.mlg";

pub(crate) enum SourceFileFilter {
    All,
    Only(BTreeSet<PathBuf>),
}

impl SourceFileFilter {
    pub(crate) fn selected_file_count(&self, collection: &SourceCollection) -> usize {
        match self {
            Self::All => collection.source_files.len(),
            Self::Only(files) => collection
                .source_files
                .iter()
                .filter(|file| files.contains(*file))
                .count(),
        }
    }

    pub(crate) fn allows(&self, event: &Event) -> bool {
        match self {
            Self::All => true,
            Self::Only(files) => event_file_path(event).is_some_and(|path| files.contains(path)),
        }
    }

    pub(crate) fn allows_path(&self, path: &Path) -> bool {
        match self {
            Self::All => true,
            Self::Only(files) => files.contains(path) || files.contains(&normalize_path(path)),
        }
    }
}

impl SourceCollection {
    pub(crate) fn load(root: &Path, event_log: &mut EventLog, origin: &str) -> Self {
        Self::load_internal(root, event_log, origin, false)
    }

    pub(crate) fn load_allowing_missing_ids(
        root: &Path,
        event_log: &mut EventLog,
        origin: &str,
    ) -> Self {
        Self::load_internal(root, event_log, origin, true)
    }

    fn load_internal(
        root: &Path,
        event_log: &mut EventLog,
        origin: &str,
        allow_missing_ids: bool,
    ) -> Self {
        let root = normalize_path(root);
        let root = match find_collection_root(&root) {
            Some(collection_root) => {
                validate_config_file(&collection_root.join(CONFIG_FILE), event_log, origin);
                collection_root
            }
            None => root,
        };

        event_log.system_debug(
            Some(origin),
            format!("Using source collection root {}", root.display()),
        );

        let source_files = resolve_collection_source_files(&root, event_log, origin);
        let loaded_source_files = load_source_files_read_only(&source_files.source_files);
        Self::new(root, source_files, loaded_source_files, allow_missing_ids)
    }

    fn new(
        root: PathBuf,
        source_files: SourceFileDiscovery,
        loaded_source_files: BTreeMap<PathBuf, LoadedProtoSource>,
        allow_missing_ids: bool,
    ) -> Self {
        Self {
            root,
            source_files: source_files.source_files,
            source_file_view_metadata: source_files.view_metadata,
            source_directory_view_metadata: source_files.directory_metadata,
            #[cfg(test)]
            toc_files: source_files.toc_files,
            preface_files: source_files.preface_files,
            parsed_files: Vec::new(),
            parsed_preface_files: Vec::new(),
            loaded_source_files,
            proto_groups: BTreeMap::new(),
            view_type_info: CollectionTypeInfo::new(),
            allow_missing_ids,
        }
    }

    pub(crate) fn source_files(&self) -> &[PathBuf] {
        &self.source_files
    }

    #[cfg(test)]
    pub(crate) fn toc_files(&self) -> &[PathBuf] {
        &self.toc_files
    }

    pub(crate) fn parsed_files(&self) -> &[ParsedSourceFile] {
        &self.parsed_files
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn run_check_passes(&mut self, event_log: &mut EventLog, origin: &str) {
        self.run_check_passes_collecting_type_info(event_log, origin, None);
    }

    /// Runs the ordinary check while retaining every file's expression types
    /// for `mlg view`/`mlg export`.
    pub(crate) fn run_view_check_passes(&mut self, event_log: &mut EventLog, origin: &str) {
        self.parse_structural(event_log, origin);
        self.check_text_fences(event_log, origin);
        let files = self.semantic_files();
        self.view_type_info = check_documents_collecting_all_type_info_with_options(
            &files,
            event_log,
            self.allow_missing_ids,
        );
    }

    /// Runs check passes while retaining expression types only for `target_file`.
    /// Phase 1 still indexes all collection definitions, while Phase 2 validates
    /// only `target_file` for fast focused view refreshes.
    pub(crate) fn run_single_file_view_check_passes(
        &mut self,
        target_file: &Path,
        event_log: &mut EventLog,
        origin: &str,
    ) -> PathBuf {
        let resolved_target = if target_file.is_absolute() {
            normalize_path(target_file)
        } else {
            normalize_path(&self.root.join(target_file))
        };
        let mut selected = BTreeSet::new();
        selected.insert(resolved_target.clone());
        let filter = SourceFileFilter::Only(selected);
        let doc_type_info = self.run_check_passes_filtered(
            event_log,
            origin,
            &filter,
            Some(&resolved_target),
        );
        self.view_type_info.clear();
        self.view_type_info
            .insert(resolved_target.clone(), doc_type_info);
        resolved_target
    }

    /// Runs the check passes and, when `type_info_for` names a file of this
    /// collection, returns the types resolved for that file's lines.
    pub(crate) fn run_check_passes_collecting_type_info(
        &mut self,
        event_log: &mut EventLog,
        origin: &str,
        type_info_for: Option<&Path>,
    ) -> DocumentTypeInfo {
        self.parse_structural(event_log, origin);
        self.check_text_fences(event_log, origin);
        self.check_semantics(event_log, type_info_for, None)
    }

    pub(crate) fn run_check_passes_filtered(
        &mut self,
        event_log: &mut EventLog,
        origin: &str,
        filter: &SourceFileFilter,
        type_info_for: Option<&Path>,
    ) -> DocumentTypeInfo {
        match filter {
            SourceFileFilter::All => {
                self.run_check_passes_collecting_type_info(event_log, origin, type_info_for)
            }
            SourceFileFilter::Only(selected) => {
                let mut pass_event_log = EventLog::new();
                self.parse_structural(&mut pass_event_log, origin);
                self.check_text_fences(&mut pass_event_log, origin);
                let type_info =
                    self.check_semantics(&mut pass_event_log, type_info_for, Some(selected));

                for event in pass_event_log.events() {
                    if filter.allows(event) {
                        event_log.push(event.clone());
                    }
                }
                type_info
            }
        }
    }

    pub(crate) fn diagnostic_filter(
        &self,
        root: &Path,
        paths: &[PathBuf],
        event_log: &mut EventLog,
        origin: &str,
    ) -> SourceFileFilter {
        if paths.is_empty() {
            return SourceFileFilter::All;
        }

        let mut selected_files = resolve_filter_source_files(root, paths, event_log, origin)
            .into_iter()
            .map(|file| normalize_path(&file))
            .collect::<BTreeSet<_>>();
        let collection_files = self.normalized_source_files();

        selected_files.retain(|file| {
            let in_collection = collection_files.contains(file);
            if !in_collection {
                event_log.user_error_at_path(
                    Some(origin),
                    file.clone(),
                    "Path is not part of the source collection",
                );
            }
            in_collection
        });

        SourceFileFilter::Only(selected_files)
    }

    pub(crate) fn parse_structural(&mut self, event_log: &mut EventLog, origin: &str) {
        self.parsed_files.clear();
        self.parsed_preface_files.clear();
        self.proto_groups.clear();

        let source_inputs: Vec<(PathBuf, Option<LoadedProtoSource>, SourceFileViewMetadata)> = self
            .source_files
            .iter()
            .map(|file| {
                let loaded = self.loaded_source_files.remove(file);
                let meta = self
                    .source_file_view_metadata
                    .get(file)
                    .cloned()
                    .unwrap_or_default();
                (file.clone(), loaded, meta)
            })
            .collect();

        let parse_one = |(file, loaded, meta): (
            PathBuf,
            Option<LoadedProtoSource>,
            SourceFileViewMetadata,
        )| {
            let mut local_log = EventLog::new();
            local_log.system_debug(Some(origin), format!("Parsing {}", file.display()));
            let parsed = if let Some(loaded) = loaded {
                Some(parse_source_file_from_proto(
                    file,
                    loaded.source,
                    loaded.groups,
                    loaded.events,
                    &mut local_log,
                ))
            } else {
                parse_source_file(&file, &mut local_log, origin)
            };
            let parsed = parsed.map(|mut parsed_file| {
                parsed_file.view_metadata = meta;
                parsed_file
            });
            (parsed, local_log.into_events())
        };

        let parsed_results: Vec<(Option<ParsedSourceFile>, Vec<Event>)> =
            if source_inputs.len() <= 2 {
                source_inputs.into_iter().map(parse_one).collect()
            } else {
                source_inputs.into_par_iter().map(parse_one).collect()
            };

        for (parsed_file, local_events) in parsed_results {
            for event in local_events {
                event_log.push(event);
            }
            if let Some(parsed_file) = parsed_file {
                self.parsed_files.push(parsed_file);
            }
        }

        // Prefaces are not navigable pages, but their groups and prose are
        // still ordinary MathLingua and receive the same structural and
        // semantic checks as page files.
        let preface_results: Vec<(Option<ParsedSourceFile>, Vec<Event>)> =
            if self.preface_files.len() <= 2 {
                self.preface_files
                    .iter()
                    .map(|(_, file)| {
                        let mut local_log = EventLog::new();
                        let parsed = parse_source_file(file, &mut local_log, origin);
                        (parsed, local_log.into_events())
                    })
                    .collect()
            } else {
                self.preface_files
                    .par_iter()
                    .map(|(_, file)| {
                        let mut local_log = EventLog::new();
                        let parsed = parse_source_file(file, &mut local_log, origin);
                        (parsed, local_log.into_events())
                    })
                    .collect()
            };
        for (parsed_file, local_events) in preface_results {
            for event in local_events {
                event_log.push(event);
            }
            if let Some(parsed_file) = parsed_file {
                self.parsed_preface_files.push(parsed_file);
            }
        }
    }

    fn check_text_fences(&self, event_log: &mut EventLog, origin: &str) {
        for file in &self.parsed_files {
            crate::backend::text_fence::check_text_fence_syntax(
                &file.path,
                &file.source,
                event_log,
                origin,
            );
        }
        for file in &self.parsed_preface_files {
            crate::backend::text_fence::check_text_fence_syntax(
                &file.path,
                &file.source,
                event_log,
                origin,
            );
        }
    }

    fn check_semantics(
        &self,
        event_log: &mut EventLog,
        type_info_for: Option<&Path>,
        only_files: Option<&BTreeSet<PathBuf>>,
    ) -> DocumentTypeInfo {
        let files = self.semantic_files();
        check_documents_collecting_type_info_filtered(
            &files,
            event_log,
            type_info_for,
            only_files,
            self.allow_missing_ids,
        )
    }

    fn semantic_files(&self) -> Vec<ParsedSourceFile> {
        self.parsed_files
            .iter()
            .chain(&self.parsed_preface_files)
            .cloned()
            .collect()
    }

    pub(crate) fn all_parsed_files(&self) -> impl Iterator<Item = &ParsedSourceFile> {
        self.parsed_files.iter().chain(&self.parsed_preface_files)
    }

    pub(crate) fn build_view(&mut self, event_log: &mut EventLog) -> Option<CollectionView> {
        build_collection_view_with_cached_proto_groups(
            &self.root,
            &self.parsed_files,
            &self.source_directory_view_metadata,
            &self.preface_files,
            &self.view_type_info,
            &mut self.proto_groups,
            event_log,
        )
    }

    /// Builds a lightweight structural/search `CollectionView` directly from the
    /// already-loaded proto-parsed files, skipping structural parsing, semantic
    /// type checking, and LaTeX/Markdown rendering.
    pub(crate) fn build_lightweight_index(
        &self,
        event_log: &mut EventLog,
    ) -> Option<CollectionView> {
        let mut files: Vec<(&Path, &SourceFileViewMetadata, &str, &[ProtoGroup])> =
            Vec::with_capacity(self.source_files.len());
        let empty_meta = SourceFileViewMetadata::default();
        for path in &self.source_files {
            let metadata = self
                .source_file_view_metadata
                .get(path)
                .unwrap_or(&empty_meta);
            if metadata.hidden {
                continue;
            }
            let Some(loaded) = self.loaded_source_files.get(path) else {
                return None;
            };
            for event in &loaded.events {
                event_log.push(event.clone());
            }
            files.push((path.as_path(), metadata, loaded.source.as_str(), loaded.groups.as_slice()));
        }
        build_lightweight_collection_index(
            &self.root,
            &files,
            &self.source_directory_view_metadata,
            &self.preface_files,
            event_log,
        )
    }

    pub(crate) fn build_single_file_view(
        &mut self,
        target_path: &Path,
        event_log: &mut EventLog,
    ) -> Option<SingleFileViewUpdate> {
        build_single_file_view_with_cached_proto_groups(
            &self.root,
            target_path,
            &self.parsed_files,
            &self.preface_files,
            &self.view_type_info,
            &mut self.proto_groups,
            event_log,
        )
    }

    fn normalized_source_files(&self) -> BTreeSet<PathBuf> {
        self.source_files.iter().cloned().collect()
    }
}

/// The `.mlg` source files of the collection rooted at `root`, in discovery order.
pub(crate) fn collection_source_files(
    root: &Path,
    event_log: &mut EventLog,
    origin: &str,
) -> Vec<PathBuf> {
    resolve_collection_source_files(root, event_log, origin).source_files
}

/// Inserts missing UUID `Id:` sections into all source and preface files of the
/// collection rooted at `root`, returning how many files were updated.
pub(crate) fn ensure_collection_ids(root: &Path, event_log: &mut EventLog, origin: &str) -> usize {
    let source_files = resolve_collection_source_files(root, event_log, origin);
    let mut all_paths = source_files.source_files;
    all_paths.extend(source_files.preface_files.into_iter().map(|(_, p)| p));
    let (_, updated) = ensure_source_file_ids(&all_paths, event_log, origin);
    updated
}

/// Loads and proto-parses every `.mlg` file belonging to the collection rooted
/// at `root` (both regular pages and `_preface_.mlg` files) in parallel without
/// modifying any files on disk.
pub(crate) fn load_collection_proto_groups(
    root: &Path,
    event_log: &mut EventLog,
    origin: &str,
) -> Vec<(PathBuf, Vec<ProtoGroup>)> {
    let discovery = resolve_collection_source_files(root, event_log, origin);
    let mut all_paths = discovery.source_files;
    all_paths.extend(discovery.preface_files.into_iter().map(|(_, path)| path));

    let load_one = |path: PathBuf| -> Result<(PathBuf, Vec<ProtoGroup>), (PathBuf, io::Error)> {
        let source = fs::read_to_string(&path).map_err(|error| (path.clone(), error))?;
        let loaded = parse_proto_source(source);
        Ok((path, loaded.groups))
    };

    let results: Vec<Result<(PathBuf, Vec<ProtoGroup>), (PathBuf, io::Error)>> =
        if all_paths.len() <= 2 {
            all_paths.into_iter().map(load_one).collect()
        } else {
            all_paths.into_par_iter().map(load_one).collect()
        };

    let mut loaded_groups = Vec::with_capacity(results.len());
    for result in results {
        match result {
            Ok(entry) => loaded_groups.push(entry),
            Err((path, error)) => event_log.user_error_at_path(
                Some(origin),
                path,
                format!("Failed to read file: {error}"),
            ),
        }
    }
    loaded_groups
}

pub(crate) fn find_collection_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|directory| directory.join(CONFIG_FILE).is_file())
        .map(Path::to_path_buf)
}

// =============================================================================

struct LoadedProtoSource {
    source: String,
    groups: Vec<ProtoGroup>,
    events: Vec<Event>,
}

#[derive(Default)]
struct SourceFileDiscovery {
    source_files: Vec<PathBuf>,
    view_metadata: BTreeMap<PathBuf, SourceFileViewMetadata>,
    directory_metadata: Vec<(PathBuf, SourceFileViewMetadata)>,
    toc_files: Vec<PathBuf>,
    /// `(directory, preface file)` pairs for directories with a `_preface_.mlg`.
    preface_files: Vec<(PathBuf, PathBuf)>,
    seen_source_files: BTreeSet<PathBuf>,
    seen_directories: BTreeSet<PathBuf>,
    seen_toc_files: BTreeSet<PathBuf>,
}

impl SourceFileDiscovery {
    fn add_preface_file(&mut self, directory: PathBuf, preface: PathBuf) {
        self.preface_files
            .push((normalize_path(&directory), normalize_path(&preface)));
    }

    fn add_source_file(&mut self, path: PathBuf, metadata: SourceFileViewMetadata) {
        let normalized = normalize_path(&path);
        if self.seen_source_files.insert(normalized.clone()) {
            self.source_files.push(normalized.clone());
        }
        self.view_metadata.insert(normalized, metadata);
    }

    fn add_toc_file(&mut self, path: PathBuf) {
        let normalized = normalize_path(&path);
        if self.seen_toc_files.insert(normalized.clone()) {
            self.toc_files.push(normalized);
        }
    }

    fn add_directory(&mut self, path: PathBuf, metadata: SourceFileViewMetadata) {
        let normalized = normalize_path(&path);
        if self.seen_directories.insert(normalized.clone()) {
            self.directory_metadata.push((normalized, metadata));
            return;
        }

        if let Some((_, existing_metadata)) = self
            .directory_metadata
            .iter_mut()
            .find(|(existing_path, _)| existing_path == &normalized)
        {
            *existing_metadata = metadata;
        }
    }
}

#[derive(Clone, Debug)]
enum DirectoryChild {
    Directory(PathBuf),
    SourceFile(PathBuf),
    PrefaceFile(PathBuf),
    TocFile(PathBuf),
    Other,
}

impl DirectoryChild {
    fn name(&self) -> String {
        match self {
            DirectoryChild::Directory(path) | DirectoryChild::SourceFile(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("<unknown>")
                .to_string(),
            DirectoryChild::PrefaceFile(_) => PREFACE_FILE.to_string(),
            DirectoryChild::TocFile(_) => "toc".to_string(),
            DirectoryChild::Other => "<unknown>".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
struct TocEntry {
    name: String,
    row: usize,
    view_metadata: SourceFileViewMetadata,
}

fn resolve_collection_source_files(
    root: &Path,
    event_log: &mut EventLog,
    origin: &str,
) -> SourceFileDiscovery {
    let mut discovery = SourceFileDiscovery::default();
    collect_source_files(
        collection_source_root(root),
        &mut discovery,
        event_log,
        origin,
    );
    discovery
}

fn collection_source_root(root: &Path) -> PathBuf {
    let content_dir = root.join(CONTENT_DIR);
    if content_dir.is_dir() {
        content_dir
    } else {
        root.to_path_buf()
    }
}

fn load_source_files_read_only(files: &[PathBuf]) -> BTreeMap<PathBuf, LoadedProtoSource> {
    if files.len() <= 2 {
        let mut loaded_files = BTreeMap::new();
        for file in files {
            let Ok(source) = fs::read_to_string(file) else {
                continue;
            };
            loaded_files.insert(file.clone(), parse_proto_source(source));
        }
        return loaded_files;
    }

    files
        .par_iter()
        .filter_map(|file| {
            let source = fs::read_to_string(file).ok()?;
            Some((file.clone(), parse_proto_source(source)))
        })
        .collect()
}

fn ensure_source_file_ids(
    files: &[PathBuf],
    event_log: &mut EventLog,
    origin: &str,
) -> (BTreeMap<PathBuf, LoadedProtoSource>, usize) {
    let mut records = Vec::new();
    let mut used_ids = BTreeSet::new();

    for file in files {
        let Ok(source) = fs::read_to_string(file) else {
            continue;
        };
        let loaded = parse_proto_source(source);
        for id in loaded.groups.iter().filter_map(top_level_group_id) {
            used_ids.insert(id);
        }
        records.push((file.clone(), loaded));
    }

    let mut loaded_files = BTreeMap::new();
    let mut updated_count = 0usize;
    for (file, mut loaded) in records {
        if let Some(updated) =
            source_with_generated_ids(&loaded.source, &loaded.groups, &mut used_ids)
        {
            match fs::write(&file, &updated) {
                Ok(()) => {
                    loaded = parse_proto_source(updated);
                    updated_count += 1;
                }
                Err(error) => event_log.user_error_at_path(
                    Some(origin),
                    file.clone(),
                    format!("Failed to write generated Id sections: {error}"),
                ),
            }
        }
        loaded_files.insert(file, loaded);
    }

    (loaded_files, updated_count)
}

fn parse_proto_source(source: String) -> LoadedProtoSource {
    let mut event_log = EventLog::new();
    let groups = ProtoParser::new(&source, &mut event_log).parse();
    LoadedProtoSource {
        source,
        groups,
        events: event_log.events().to_vec(),
    }
}

fn source_with_generated_ids(
    source: &str,
    groups: &[ProtoGroup],
    used_ids: &mut BTreeSet<String>,
) -> Option<String> {
    let lines = source.split('\n').collect::<Vec<_>>();
    let mut output = Vec::new();
    let mut cursor = 0usize;
    let mut changed = false;

    for (index, group) in groups.iter().enumerate() {
        let start = group.metadata.row.min(lines.len());
        let next_start = groups
            .get(index + 1)
            .map(|next| next.metadata.row)
            .unwrap_or(lines.len())
            .min(lines.len());

        if start < cursor || next_start < cursor {
            continue;
        }

        // Do not let the backward scan cross source that the proto parser consumed
        // as part of this group. In particular, a multiline text value can contain
        // blank lines and can end with a Markdown line beginning `--`; treating
        // those source lines as an inter-item gap would put the generated Id inside
        // the quoted value.
        let group_end = group_last_row(group).saturating_add(1).min(next_start);
        let mut insertion = next_start;
        while insertion > group_end && is_trailing_id_gap(lines[insertion - 1]) {
            insertion -= 1;
        }

        output.extend(
            lines[cursor..insertion]
                .iter()
                .map(|line| (*line).to_string()),
        );

        if is_top_level_item_group(group) && !has_top_level_id_section(group) {
            output.push(format!("Id: \"{}\"", generate_unique_id(used_ids)));
            changed = true;
        }

        output.extend(
            lines[insertion..next_start]
                .iter()
                .map(|line| (*line).to_string()),
        );
        cursor = next_start;
    }

    output.extend(lines[cursor..].iter().map(|line| (*line).to_string()));

    changed.then(|| output.join("\n"))
}

fn is_trailing_id_gap(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty() || trimmed.starts_with("--")
}

/// The final source row consumed by a proto group, including multiline quoted
/// text and formulation arguments.
fn group_last_row(group: &ProtoGroup) -> usize {
    group
        .sections
        .iter()
        .map(section_last_row)
        .max()
        .unwrap_or(group.metadata.row)
}

fn section_last_row(section: &ProtoSection) -> usize {
    let own = section.metadata.row
        + section
            .inline_argument
            .as_deref()
            .map(|argument| argument.matches('\n').count())
            .unwrap_or(0);
    section
        .arguments
        .iter()
        .map(argument_last_row)
        .max()
        .unwrap_or(own)
        .max(own)
}

fn argument_last_row(argument: &ProtoArgument) -> usize {
    match argument {
        ProtoArgument::Formulation(formulation) => {
            formulation.metadata.row + formulation.text.matches('\n').count()
        }
        ProtoArgument::Text(text) => text.metadata.row + text.text.matches('\n').count(),
        ProtoArgument::Group(group) => group_last_row(group),
    }
}

fn is_top_level_item_group(group: &ProtoGroup) -> bool {
    group
        .sections
        .first()
        .is_some_and(|section| is_top_level_item_label(&section.label))
}

fn is_top_level_item_label(label: &str) -> bool {
    TopLevelItem::is_kind_label(label)
}

fn has_top_level_id_section(group: &ProtoGroup) -> bool {
    group.sections.iter().any(|section| section.label == "Id")
}

fn generate_unique_id(used_ids: &mut BTreeSet<String>) -> String {
    loop {
        let id = Uuid::new_v4().to_string();
        if used_ids.insert(id.clone()) {
            return id;
        }
    }
}

fn resolve_filter_source_files(
    root: &Path,
    paths: &[PathBuf],
    event_log: &mut EventLog,
    origin: &str,
) -> Vec<PathBuf> {
    let mut files = BTreeSet::new();

    for path in paths {
        if let Some(resolved_path) = resolve_input_path(root, path, event_log, origin) {
            collect_filter_source_files(resolved_path, &mut files, event_log, origin);
        }
    }

    files.into_iter().collect()
}

fn resolve_input_path(
    root: &Path,
    path: &Path,
    event_log: &mut EventLog,
    origin: &str,
) -> Option<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };

    match joined.canonicalize() {
        Ok(path) => Some(path),
        Err(error) => {
            event_log.user_error_at_path(
                Some(origin),
                joined,
                format!("Failed to resolve path: {error}"),
            );
            None
        }
    }
}

fn collect_source_files(
    target: PathBuf,
    discovery: &mut SourceFileDiscovery,
    event_log: &mut EventLog,
    origin: &str,
) {
    match fs::metadata(&target) {
        Ok(metadata) if metadata.is_dir() => {
            collect_directory_source_files(&target, discovery, event_log, origin, false);
        }
        Ok(metadata) if metadata.is_file() => {
            if is_mathlingua_source_file(&target) {
                discovery.add_source_file(target, SourceFileViewMetadata::default());
            } else {
                event_log.user_error_at_path(Some(origin), target, "Not a .mlg file");
            }
        }
        Ok(_) => event_log.user_error_at_path(Some(origin), target, "Unsupported filesystem entry"),
        Err(error) => event_log.user_error_at_path(
            Some(origin),
            target,
            format!("Failed to read path: {error}"),
        ),
    }
}

fn collect_directory_source_files(
    directory: &Path,
    discovery: &mut SourceFileDiscovery,
    event_log: &mut EventLog,
    origin: &str,
    inherited_hidden: bool,
) {
    let entries = match read_directory_entries(directory) {
        Ok(entries) => entries,
        Err(error) => {
            event_log.user_error_at_path(
                Some(origin),
                directory.to_path_buf(),
                format!("Failed to read directory: {error}"),
            );
            return;
        }
    };

    let mut children = directory_children(entries);
    if let Some(preface_path) = preface_file_path(&children) {
        discovery.add_preface_file(directory.to_path_buf(), preface_path);
    }
    if let Some(toc_path) = toc_file_path(&children) {
        discovery.add_toc_file(toc_path.clone());
        collect_directory_source_files_from_toc(
            &toc_path,
            &children,
            discovery,
            event_log,
            origin,
            inherited_hidden,
        );
        return;
    }

    children.sort_by(directory_child_order);
    for child in children {
        collect_directory_child(
            child,
            SourceFileViewMetadata::default(),
            discovery,
            event_log,
            origin,
            inherited_hidden,
        );
    }
}

fn collect_filter_source_files(
    target: PathBuf,
    files: &mut BTreeSet<PathBuf>,
    event_log: &mut EventLog,
    origin: &str,
) {
    match fs::metadata(&target) {
        Ok(metadata) if metadata.is_dir() => {
            collect_filter_directory_source_files(&target, files, event_log, origin);
        }
        Ok(metadata) if metadata.is_file() => {
            if is_mathlingua_source_file(&target) {
                files.insert(target);
            } else {
                event_log.user_error_at_path(Some(origin), target, "Not a .mlg file");
            }
        }
        Ok(_) => event_log.user_error_at_path(Some(origin), target, "Unsupported filesystem entry"),
        Err(error) => event_log.user_error_at_path(
            Some(origin),
            target,
            format!("Failed to read path: {error}"),
        ),
    }
}

fn collect_filter_directory_source_files(
    directory: &Path,
    files: &mut BTreeSet<PathBuf>,
    event_log: &mut EventLog,
    origin: &str,
) {
    let entries = match read_directory_entries(directory) {
        Ok(entries) => entries,
        Err(error) => {
            event_log.user_error_at_path(
                Some(origin),
                directory.to_path_buf(),
                format!("Failed to read directory: {error}"),
            );
            return;
        }
    };

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type().ok();
        let is_directory = file_type.as_ref().is_some_and(fs::FileType::is_dir)
            || file_type.as_ref().is_some_and(fs::FileType::is_symlink) && path.is_dir();
        let is_file = file_type.as_ref().is_some_and(fs::FileType::is_file)
            || file_type.as_ref().is_some_and(fs::FileType::is_symlink) && path.is_file();

        if is_directory {
            collect_filter_directory_source_files(&path, files, event_log, origin);
        } else if is_file && is_mathlingua_source_file(&path) {
            files.insert(path);
        }
    }
}

fn directory_children(entries: Vec<fs::DirEntry>) -> Vec<DirectoryChild> {
    entries
        .into_iter()
        .map(|entry| {
            let path = entry.path();
            let file_type = entry.file_type().ok();
            let is_directory = file_type.as_ref().is_some_and(fs::FileType::is_dir)
                || file_type.as_ref().is_some_and(fs::FileType::is_symlink) && path.is_dir();
            let is_file = file_type.as_ref().is_some_and(fs::FileType::is_file)
                || file_type.as_ref().is_some_and(fs::FileType::is_symlink) && path.is_file();

            if is_directory {
                DirectoryChild::Directory(path)
            } else if is_file && is_preface_file(&path) {
                DirectoryChild::PrefaceFile(path)
            } else if is_file && is_mathlingua_source_file(&path) {
                DirectoryChild::SourceFile(path)
            } else if is_file && path.file_name().is_some_and(|name| name == "toc") {
                DirectoryChild::TocFile(path)
            } else {
                DirectoryChild::Other
            }
        })
        .collect()
}

fn toc_file_path(children: &[DirectoryChild]) -> Option<PathBuf> {
    children.iter().find_map(|child| match child {
        DirectoryChild::TocFile(path) => Some(path.clone()),
        _ => None,
    })
}

fn preface_file_path(children: &[DirectoryChild]) -> Option<PathBuf> {
    children.iter().find_map(|child| match child {
        DirectoryChild::PrefaceFile(path) => Some(path.clone()),
        _ => None,
    })
}

fn collect_directory_child(
    child: DirectoryChild,
    metadata: SourceFileViewMetadata,
    discovery: &mut SourceFileDiscovery,
    event_log: &mut EventLog,
    origin: &str,
    inherited_hidden: bool,
) {
    let metadata = merged_child_metadata(metadata, inherited_hidden);

    match child {
        DirectoryChild::Directory(path) => {
            discovery.add_directory(path.clone(), metadata.clone());
            collect_directory_source_files(&path, discovery, event_log, origin, metadata.hidden);
        }
        DirectoryChild::SourceFile(path) => {
            discovery.add_source_file(path, metadata);
        }
        DirectoryChild::PrefaceFile(_) | DirectoryChild::TocFile(_) | DirectoryChild::Other => {}
    }
}

fn collect_directory_source_files_from_toc(
    toc_path: &Path,
    children: &[DirectoryChild],
    discovery: &mut SourceFileDiscovery,
    event_log: &mut EventLog,
    origin: &str,
    inherited_hidden: bool,
) {
    let direct_children = direct_toc_children_by_name(children);
    let toc_entries = parse_toc_entries(toc_path, event_log, origin);
    let mut listed_children = BTreeSet::new();

    for entry in toc_entries {
        if !listed_children.insert(entry.name.clone()) {
            event_log.user_error_at_file_row(
                Some(origin),
                toc_path.to_path_buf(),
                entry.row,
                format!("Duplicate toc entry `{}`", entry.name),
            );
            continue;
        }

        let Some(child) = direct_children.get(&entry.name) else {
            event_log.user_error_at_file_row(
                Some(origin),
                toc_path.to_path_buf(),
                entry.row,
                format!(
                    "toc entry `{}` does not match an existing .mlg file or directory",
                    entry.name
                ),
            );
            continue;
        };

        collect_directory_child(
            child.clone(),
            entry.view_metadata,
            discovery,
            event_log,
            origin,
            inherited_hidden,
        );
    }

    let mut unlisted_children = direct_children
        .iter()
        .filter(|(name, _)| !listed_children.contains(*name))
        .map(|(_, child)| child.clone())
        .collect::<Vec<_>>();
    unlisted_children.sort_by(directory_child_order);
    for child in unlisted_children {
        event_log.user_error_at_path(
            Some(origin),
            toc_path.to_path_buf(),
            format!("Directory toc is missing entry `{}`", child.name()),
        );
        collect_directory_child(
            child,
            SourceFileViewMetadata::default(),
            discovery,
            event_log,
            origin,
            inherited_hidden,
        );
    }
}

fn direct_toc_children_by_name(children: &[DirectoryChild]) -> BTreeMap<String, DirectoryChild> {
    children
        .iter()
        .filter_map(|child| match child {
            DirectoryChild::Directory(_) | DirectoryChild::SourceFile(_) => {
                Some((child.name(), child.clone()))
            }
            _ => None,
        })
        .collect()
}

fn parse_toc_entries(toc_path: &Path, event_log: &mut EventLog, origin: &str) -> Vec<TocEntry> {
    let contents = match fs::read_to_string(toc_path) {
        Ok(contents) => contents,
        Err(error) => {
            event_log.user_error_at_path(
                Some(origin),
                toc_path.to_path_buf(),
                format!("Failed to read toc file: {error}"),
            );
            return Vec::new();
        }
    };

    contents
        .lines()
        .enumerate()
        .filter_map(|(index, line)| parse_toc_line(toc_path, index + 1, line, event_log, origin))
        .collect()
}

fn parse_toc_line(
    toc_path: &Path,
    row: usize,
    line: &str,
    event_log: &mut EventLog,
    origin: &str,
) -> Option<TocEntry> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    let (name, directive) = match line.split_once("->") {
        Some((name, directive)) => (name.trim(), Some(directive.trim())),
        None => (line, None),
    };

    if name.is_empty() {
        event_log.user_error_at_file_row(
            Some(origin),
            toc_path.to_path_buf(),
            row,
            "Missing toc file name",
        );
        return None;
    }

    if name.contains('/') || name.contains('\\') {
        event_log.user_error_at_file_row(
            Some(origin),
            toc_path.to_path_buf(),
            row,
            "toc entries must be direct .mlg file or directory names",
        );
        return None;
    }

    let view_metadata = match directive {
        Some("") => {
            event_log.user_error_at_file_row(
                Some(origin),
                toc_path.to_path_buf(),
                row,
                "toc entry title cannot be empty",
            );
            return None;
        }
        Some("HIDDEN") => SourceFileViewMetadata {
            hidden: true,
            title: None,
        },
        Some(title) => SourceFileViewMetadata {
            hidden: false,
            title: Some(title.to_string()),
        },
        None => SourceFileViewMetadata::default(),
    };

    Some(TocEntry {
        name: name.to_string(),
        row,
        view_metadata,
    })
}

fn merged_child_metadata(
    metadata: SourceFileViewMetadata,
    inherited_hidden: bool,
) -> SourceFileViewMetadata {
    SourceFileViewMetadata {
        hidden: inherited_hidden || metadata.hidden,
        title: metadata.title,
    }
}

fn directory_child_order(left: &DirectoryChild, right: &DirectoryChild) -> std::cmp::Ordering {
    directory_child_sort_key(left).cmp(&directory_child_sort_key(right))
}

fn directory_child_sort_key(child: &DirectoryChild) -> (String, String) {
    match child {
        DirectoryChild::Directory(path) => (
            display_sort_key(
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(""),
            ),
            path.display().to_string(),
        ),
        DirectoryChild::SourceFile(path) => (
            display_sort_key(
                path.file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default(),
            ),
            path.display().to_string(),
        ),
        DirectoryChild::PrefaceFile(path) | DirectoryChild::TocFile(path) => {
            ("".to_string(), path.display().to_string())
        }
        DirectoryChild::Other => ("".to_string(), String::new()),
    }
}

fn display_sort_key(segment: &str) -> String {
    segment.replace('_', " ").to_lowercase()
}

fn read_directory_entries(directory: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries = fs::read_dir(directory)?.collect::<Result<Vec<_>, io::Error>>()?;
    entries.sort_by_key(fs::DirEntry::path);
    Ok(entries)
}

fn is_mathlingua_source_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mlg"))
}

fn is_preface_file(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some(PREFACE_FILE)
}

fn normalize_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn event_file_path(event: &Event) -> Option<&Path> {
    event
        .as_message()
        .and_then(|message| match message.location.as_ref()? {
            EventLocation::File { path, .. } => Some(path.as_path()),
            EventLocation::InMemory { .. } => None,
        })
}

// =============================================================================

pub(crate) struct SourceCollection {
    root: PathBuf,
    source_files: Vec<PathBuf>,
    source_file_view_metadata: BTreeMap<PathBuf, SourceFileViewMetadata>,
    source_directory_view_metadata: Vec<(PathBuf, SourceFileViewMetadata)>,
    #[cfg(test)]
    toc_files: Vec<PathBuf>,
    preface_files: Vec<(PathBuf, PathBuf)>,
    parsed_files: Vec<ParsedSourceFile>,
    parsed_preface_files: Vec<ParsedSourceFile>,
    loaded_source_files: BTreeMap<PathBuf, LoadedProtoSource>,
    proto_groups: BTreeMap<PathBuf, Vec<ProtoGroup>>,
    view_type_info: CollectionTypeInfo,
    allow_missing_ids: bool,
}

#[cfg(test)]
mod tests {
    use super::{PREFACE_FILE, SourceCollection, SourceFileFilter, find_collection_root};
    use crate::backend::config::default_config_contents;
    use crate::events::{Event, EventLog, Scope};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_TEST_DIR_ID: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn source_collection_load_collects_all_mlg_files_under_root() {
        let temp_dir = TestDir::new();
        let docs = temp_dir.path().join("docs");
        let nested = docs.join("nested");
        let extra = temp_dir.path().join("extra.mlg");

        fs::create_dir_all(&nested).unwrap();
        fs::write(docs.join("a.mlg"), "Defines: A\n").unwrap();
        fs::write(nested.join("b.mlg"), "Defines: B\n").unwrap();
        fs::write(&extra, "Defines: C\n").unwrap();

        let mut event_log = EventLog::new();
        let collection =
            SourceCollection::load(temp_dir.path(), &mut event_log, "source_collection");

        assert!(user_events(&event_log).is_empty());
        assert_eq!(collection.source_files().len(), 3);
    }

    #[test]
    fn source_collection_load_prefers_content_directory_when_present() {
        let temp_dir = TestDir::new();
        let content = temp_dir.path().join("content");
        let generated = temp_dir.path().join("dist");

        fs::create_dir_all(&content).unwrap();
        fs::create_dir_all(&generated).unwrap();
        fs::write(temp_dir.path().join("mlg.json"), default_config_contents()).unwrap();
        fs::write(temp_dir.path().join("root_file.mlg"), "Title: \"Root\"\n").unwrap();
        fs::write(
            generated.join("generated_file.mlg"),
            "Title: \"Generated\"\n",
        )
        .unwrap();
        fs::write(content.join("source_file.mlg"), "Title: \"Source\"\n").unwrap();

        let mut event_log = EventLog::new();
        let collection =
            SourceCollection::load(temp_dir.path(), &mut event_log, "source_collection");

        assert!(user_events(&event_log).is_empty());
        assert_eq!(collection.source_files().len(), 1);
        assert!(
            collection
                .source_files()
                .first()
                .is_some_and(|path| path.ends_with("content/source_file.mlg"))
        );
    }

    #[test]
    fn source_collection_load_uses_toc_order_and_tracks_toc_files() {
        let temp_dir = TestDir::new();
        let content = temp_dir.path().join("content");
        let nested = content.join("nested_folder");

        fs::create_dir_all(&nested).unwrap();
        fs::write(content.join("alpha_file.mlg"), "Title: \"Alpha\"\n").unwrap();
        fs::write(content.join("zeta_file.mlg"), "Title: \"Zeta\"\n").unwrap();
        fs::write(content.join("hidden_file.mlg"), "Title: \"Hidden\"\n").unwrap();
        fs::write(nested.join("inside.mlg"), "Title: \"Inside\"\n").unwrap();
        fs::write(
            content.join("toc"),
            "zeta_file.mlg -> Zeta Title\nhidden_file.mlg -> HIDDEN\nnested_folder -> Nested Folder\nalpha_file.mlg\n",
        )
        .unwrap();

        let mut event_log = EventLog::new();
        let collection =
            SourceCollection::load(temp_dir.path(), &mut event_log, "source_collection");
        let collection_content = collection.root().join("content");

        assert!(user_events(&event_log).is_empty());
        assert_eq!(
            collection
                .source_files()
                .iter()
                .map(|path| path
                    .strip_prefix(&collection_content)
                    .unwrap_or(path)
                    .display()
                    .to_string())
                .collect::<Vec<_>>(),
            vec![
                "zeta_file.mlg",
                "hidden_file.mlg",
                "nested_folder/inside.mlg",
                "alpha_file.mlg",
            ]
        );
        assert_eq!(
            collection
                .source_directory_view_metadata
                .iter()
                .map(|(path, metadata)| (
                    path.strip_prefix(&collection_content)
                        .unwrap_or(path)
                        .display()
                        .to_string(),
                    metadata.title.clone()
                ))
                .filter(|(path, _)| !path.is_empty())
                .collect::<Vec<_>>(),
            vec![(
                "nested_folder".to_string(),
                Some("Nested Folder".to_string())
            )]
        );
        assert_eq!(collection.toc_files(), &[collection_content.join("toc")]);
    }

    #[test]
    fn source_collection_load_reports_toc_mismatches() {
        let temp_dir = TestDir::new();
        let content = temp_dir.path().join("content");
        let nested = content.join("extra_dir");

        fs::create_dir_all(&nested).unwrap();
        fs::write(content.join("extra_file.mlg"), "Title: \"Extra\"\n").unwrap();
        fs::write(nested.join("inside.mlg"), "Title: \"Inside\"\n").unwrap();
        fs::write(content.join("toc"), "missing_file.mlg\nmissing_dir\n").unwrap();

        let mut event_log = EventLog::new();
        let collection =
            SourceCollection::load(temp_dir.path(), &mut event_log, "source_collection");
        let messages = user_events(&event_log)
            .into_iter()
            .filter_map(|event| event.as_message().map(|message| message.message.clone()))
            .collect::<Vec<_>>();

        assert_eq!(collection.source_files().len(), 2);
        assert!(
            messages
                .iter()
                .any(|message| message.contains("missing_file.mlg")
                    && message.contains("does not match an existing .mlg file or directory"))
        );
        assert!(
            messages
                .iter()
                .any(|message| message.contains("missing_dir")
                    && message.contains("does not match an existing .mlg file or directory"))
        );
        assert!(
            messages
                .iter()
                .any(|message| message.contains("extra_file.mlg")
                    && message.contains("Directory toc is missing entry"))
        );
        assert!(messages.iter().any(|message| message.contains("extra_dir")
            && message.contains("Directory toc is missing entry")));
    }

    #[test]
    fn preface_file_is_not_a_page_and_renders_on_its_directory() {
        let temp_dir = TestDir::new();
        let content = temp_dir.path().join("content");
        let section = content.join("set_theory");

        fs::create_dir_all(&section).unwrap();
        fs::write(temp_dir.path().join("mlg.json"), default_config_contents()).unwrap();
        fs::write(content.join("toc"), "set_theory\n").unwrap();
        fs::write(section.join("toc"), "axioms.mlg\n").unwrap();
        fs::write(section.join("axioms.mlg"), "Title: \"Axioms\"\n").unwrap();
        fs::write(
            section.join(PREFACE_FILE),
            "Text: \"Intro to set theory.\"\n",
        )
        .unwrap();
        // A root preface belongs to the collection cover, not a listed directory.
        fs::write(content.join(PREFACE_FILE), "Text: \"Collection intro.\"\n").unwrap();

        let mut event_log = EventLog::new();
        let mut collection =
            SourceCollection::load(temp_dir.path(), &mut event_log, "source_collection");
        let messages = user_events(&event_log)
            .into_iter()
            .filter_map(|event| event.as_message().map(|message| message.message.clone()))
            .collect::<Vec<_>>();

        // The preface is not a navigable page and needs no toc entry.
        assert_eq!(collection.source_files().len(), 1);
        assert!(!messages.iter().any(|message| {
            message.contains(PREFACE_FILE) && message.contains("Directory toc is missing entry")
        }));

        // Its rendered contents are attached to its directory's view.
        collection.run_check_passes(&mut event_log, "source_collection");
        let view = collection
            .build_view(&mut event_log)
            .expect("view should build");
        let directory = view
            .directories
            .iter()
            .find(|directory| directory.path.ends_with("set_theory"))
            .expect("set_theory directory should be present");
        assert_eq!(directory.preface.len(), 1);

        // The root preface is attached to the collection cover.
        assert_eq!(view.preface.len(), 1);
    }

    #[test]
    fn preface_prose_receives_semantic_scope_checks() {
        let temp_dir = TestDir::new();
        let content = temp_dir.path().join("content");
        fs::create_dir_all(&content).unwrap();
        fs::write(temp_dir.path().join("mlg.json"), default_config_contents()).unwrap();
        fs::write(
            content.join(PREFACE_FILE),
            "Text: \"<<exists>>unclosed\"\nId: \"11111111-1111-4111-8111-111111111111\"\n",
        )
        .unwrap();

        let mut event_log = EventLog::new();
        let mut collection =
            SourceCollection::load(temp_dir.path(), &mut event_log, "source_collection");
        collection.run_check_passes(&mut event_log, "source_collection");

        assert!(event_log.events().iter().any(|event| {
            event
                .as_message()
                .is_some_and(|message| message.message.contains("Unclosed prose scope"))
        }));
    }

    #[test]
    fn diagnostic_filter_collects_explicit_files_and_directories() {
        let temp_dir = TestDir::new();
        let docs = temp_dir.path().join("docs");
        let nested = docs.join("nested");
        let extra = temp_dir.path().join("extra.mlg");

        fs::create_dir_all(&nested).unwrap();
        fs::write(docs.join("a.mlg"), "Defines: A\n").unwrap();
        fs::write(nested.join("b.mlg"), "Defines: B\n").unwrap();
        fs::write(&extra, "Defines: C\n").unwrap();

        let mut event_log = EventLog::new();
        let collection =
            SourceCollection::load(temp_dir.path(), &mut event_log, "source_collection");
        let filter = collection.diagnostic_filter(
            temp_dir.path(),
            &[PathBuf::from("docs"), PathBuf::from("extra.mlg")],
            &mut event_log,
            "source_collection",
        );

        assert!(user_events(&event_log).is_empty());
        assert_eq!(filter.selected_file_count(&collection), 3);
        assert!(matches!(filter, SourceFileFilter::Only(_)));
    }

    #[test]
    fn finds_collection_root_in_ancestor_directories() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let nested = root.join("content/logic");

        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("mlg.json"), default_config_contents()).unwrap();

        let discovered = find_collection_root(&nested).expect("expected collection root");

        assert_eq!(discovered, root);
    }

    fn user_events(event_log: &EventLog) -> Vec<Event> {
        event_log
            .events()
            .iter()
            .filter_map(|event| {
                event
                    .as_message()
                    .and_then(|message| (message.scope == Scope::User).then(|| event.clone()))
            })
            .collect()
    }

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let id = NEXT_TEST_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "source-collection-test-{}-{}-{}",
                std::process::id(),
                unique,
                id
            ));
            fs::create_dir(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
