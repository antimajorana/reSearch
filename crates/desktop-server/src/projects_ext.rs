//! Project item, source, and BibTeX route handlers extracted from `projects.rs`.

use super::{
    check_backlinks, check_optional, check_reference, check_text, clear_empty, edit_project,
    get_project, project_res, read_body, required, validate_id, ApiResult, ProjectItem,
    ProjectItemKind, ProjectSource, Result, MAX_ITEMS, MAX_SOURCES,
};
use crate::routes_session::{bad, conflict, not_found};
use crate::state::DesktopState;
use research_tools::tex_scan::{normalize_doi, parse_bib_entries};
use serde::Deserialize;
use std::collections::HashSet;
use tools::canon::random_hex;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemInput {
    kind: ProjectItemKind,
    text: String,
    session_id: Option<String>,
    entry_id: Option<String>,
    source_id: Option<String>,
    location: Option<String>,
    quote: Option<String>,
}

pub(crate) fn handle_add_item(state: &DesktopState, id: &str, body: &[u8]) -> ApiResult {
    let input: ItemInput = read_body(body)?;
    let item = ProjectItem {
        id: format!("item-{}", random_hex(12)),
        kind: input.kind,
        text: required(check_text(input.text, "text", 4000)?, "text")?,
        session_id: input.session_id.and_then(clear_empty),
        entry_id: input.entry_id.and_then(clear_empty),
        source_id: input.source_id.and_then(clear_empty),
        location: check_optional(input.location, "location", 256)?.and_then(clear_empty),
        quote: check_optional(input.quote, "quote", 3000)?.and_then(clear_empty),
    };
    check_reference(item.session_id.as_deref())?;
    check_reference(item.entry_id.as_deref())?;
    check_reference(item.source_id.as_deref())?;
    let project = edit_project(state, id, |project| {
        if project.items.len() >= MAX_ITEMS {
            return Err(conflict("the project has reached its research item limit"));
        }
        let ingested_source = item
            .source_id
            .as_deref()
            .filter(|id| !project.sources.iter().any(|source| source.id == *id));
        check_backlinks(
            state,
            project,
            item.session_id.as_deref(),
            item.entry_id.as_deref(),
            ingested_source,
        )?;
        project.items.push(item);
        Ok(())
    })?;
    project_res(200, project)
}

pub(crate) fn handle_delete_item(state: &DesktopState, id: &str, item_id: &str) -> ApiResult {
    validate_id(item_id)?;
    let project = edit_project(state, id, |project| {
        let index = project
            .items
            .iter()
            .position(|item| item.id == item_id)
            .ok_or_else(|| not_found(format!("project item `{item_id}` not found")))?;
        project.items.remove(index);
        Ok(())
    })?;
    project_res(200, project)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceInput {
    id: Option<String>,
    revision: Option<u64>,
    #[serde(default)]
    create_only: bool,
    title: Option<String>,
    url: Option<String>,
    doi: Option<String>,
    bibtex: Option<String>,
    notes: Option<String>,
    location: Option<String>,
    quote: Option<String>,
    session_id: Option<String>,
    source_id: Option<String>,
}

pub(super) fn validated_url(url: String) -> Result<String> {
    if url.is_empty() {
        return Ok(url);
    }
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| bad("url must use HTTP or HTTPS"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || authority.is_empty()
        || authority.contains('@')
        || url
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '\\' | '<' | '>' | '"' | '\''))
    {
        return Err(bad(
            "url must be an HTTP or HTTPS address without credentials",
        ));
    }
    Ok(url)
}

pub(super) fn validated_doi(doi: String) -> Result<String> {
    if doi.is_empty() {
        return Ok(doi);
    }
    normalize_doi(&doi)
        .filter(|id| !id.chars().any(|ch| ch.is_whitespace() || ch.is_control()))
        .ok_or_else(|| bad("invalid DOI"))
}

fn source_doi(doi: Option<&str>, url: Option<&str>, bibtex: Option<&str>) -> Option<String> {
    doi.filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| url.and_then(normalize_doi))
        .or_else(|| {
            let entries = parse_bib_entries(bibtex?);
            if entries.len() == 1 {
                return entries
                    .into_values()
                    .next()
                    .and_then(|entry| entry.doi_lower);
            }
            None
        })
}

fn set_optional(target: &mut Option<String>, value: Option<String>) {
    if let Some(value) = value {
        *target = clear_empty(value);
    }
}

impl SourceInput {
    fn checked(mut self) -> Result<Self> {
        if self.revision.is_some() && self.id.is_none() {
            return Err(bad("a paper revision requires its project source ID"));
        }
        if self.create_only && self.revision.is_some() {
            return Err(bad("a new paper cannot specify an existing revision"));
        }
        check_reference(self.id.as_deref())?;
        check_reference(self.session_id.as_deref().filter(|id| !id.is_empty()))?;
        check_reference(self.source_id.as_deref().filter(|id| !id.is_empty()))?;
        self.title = check_optional(self.title, "title", 256)?;
        self.url = check_optional(self.url, "url", 2048)?
            .map(validated_url)
            .transpose()?;
        self.doi = check_optional(self.doi, "doi", 512)?
            .map(validated_doi)
            .transpose()?;
        self.bibtex = check_optional(self.bibtex, "bibtex", 8192)?;
        self.notes = check_optional(self.notes, "notes", 4000)?;
        self.location = check_optional(self.location, "location", 256)?;
        self.quote = check_optional(self.quote, "quote", 3000)?;
        Ok(self)
    }

    fn apply(self, source: &mut ProjectSource) -> Result<()> {
        if let Some(title) = self.title {
            source.title = required(title, "title")?;
        }
        if source.title.is_empty() {
            return Err(bad("title is required"));
        }
        set_optional(&mut source.url, self.url);
        set_optional(&mut source.doi, self.doi);
        set_optional(&mut source.bibtex, self.bibtex);
        set_optional(&mut source.notes, self.notes);
        set_optional(&mut source.location, self.location);
        set_optional(&mut source.quote, self.quote);
        set_optional(&mut source.session_id, self.session_id);
        set_optional(&mut source.source_id, self.source_id);
        Ok(())
    }
}

fn source_matches(source: &ProjectSource, input: &SourceInput, doi: Option<&str>) -> bool {
    input.id.as_deref() == Some(source.id.as_str())
        || doi.is_some_and(|id| {
            source_doi(
                source.doi.as_deref(),
                source.url.as_deref(),
                source.bibtex.as_deref(),
            )
            .as_deref()
                == Some(id)
        })
        || input
            .url
            .as_deref()
            .is_some_and(|url| source.url.as_deref() == Some(url))
        || (input.source_id.is_some()
            && input.source_id == source.source_id
            && input.session_id == source.session_id)
        || (input.title.as_deref() == Some(source.title.as_str())
            && input.url.is_none()
            && source.url.is_none()
            && input.source_id.is_none()
            && source.source_id.is_none()
            && doi.is_none()
            && source.doi.is_none()
            && input.bibtex == source.bibtex)
}

pub(crate) fn handle_add_source(state: &DesktopState, id: &str, body: &[u8]) -> ApiResult {
    let input = read_body::<SourceInput>(body)?.checked()?;
    let doi = source_doi(
        input.doi.as_deref(),
        input.url.as_deref(),
        input.bibtex.as_deref(),
    );
    let project = edit_project(state, id, |project| {
        let mut matches = project
            .sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| {
                source_matches(source, &input, doi.as_deref()).then_some(index)
            });
        let matched = matches.next();
        if input.create_only && matched.is_some() {
            return Err(conflict(
                "This paper is already saved. Open it in the project library to edit it.",
            ));
        }
        if matches.next().is_some() {
            return Err(conflict(
                "the supplied identifiers refer to different project sources",
            ));
        }
        if matched.is_some_and(|index| {
            input
                .id
                .as_ref()
                .is_some_and(|id| id != &project.sources[index].id)
        }) {
            return Err(conflict("this source already has a different project ID"));
        }
        let original = matched.map(|index| &project.sources[index]);
        if let Some(revision) = input.revision {
            let saved =
                original.ok_or_else(|| not_found("this paper was removed from the project"))?;
            if saved.revision != revision {
                return Err(conflict("this paper changed since it was opened"));
            }
        }
        let mut source = match original {
            Some(source) => source.clone(),
            None if project.sources.len() < MAX_SOURCES => ProjectSource {
                id: input
                    .id
                    .clone()
                    .unwrap_or_else(|| format!("src-{}", random_hex(12))),
                ..ProjectSource::default()
            },
            None => return Err(conflict("the project has reached its source limit")),
        };
        input.apply(&mut source)?;
        // Editing notes on a saved source does not recreate its historical backlink.
        if original.is_none_or(|old| {
            old.session_id != source.session_id || old.source_id != source.source_id
        }) {
            check_backlinks(
                state,
                project,
                source.session_id.as_deref(),
                None,
                source.source_id.as_deref(),
            )?;
        }
        if original != Some(&source) {
            source.revision = source
                .revision
                .checked_add(1)
                .ok_or_else(|| conflict("the paper revision counter is exhausted"))?;
        }
        match matched {
            Some(index) => project.sources[index] = source,
            None => project.sources.push(source),
        }
        Ok(())
    })?;
    project_res(200, project)
}

pub(crate) fn handle_delete_source(
    state: &DesktopState,
    id: &str,
    source_id: &str,
    revision: Option<&str>,
) -> ApiResult {
    validate_id(source_id)?;
    let expected = revision
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| bad("the paper revision must be an unsigned integer"))?;
    let project = edit_project(state, id, |project| {
        let index = project
            .sources
            .iter()
            .position(|source| source.id == source_id)
            .ok_or_else(|| not_found(format!("project source `{source_id}` not found")))?;
        if expected.is_some_and(|revision| revision != project.sources[index].revision) {
            return Err(conflict("this paper changed since it was opened"));
        }
        project.sources.remove(index);
        for item in &mut project.items {
            if item.source_id.as_deref() == Some(source_id) {
                item.source_id = None;
            }
        }
        Ok(())
    })?;
    project_res(200, project)
}

pub(crate) fn export_bibtex(
    state: &DesktopState,
    id: &str,
    format: Option<&str>,
) -> Result<Vec<u8>> {
    if format.is_some_and(|format| format != "bib") {
        return Err(bad("project export supports only format=bib"));
    }
    let project = get_project(state, id)?;
    let mut seen = HashSet::new();
    let entries: Vec<_> = project
        .sources
        .iter()
        .filter_map(|source| source.bibtex.as_deref())
        .map(str::trim)
        .filter(|entry| !entry.is_empty() && seen.insert(*entry))
        .collect();
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    Ok(format!("{}\n", entries.join("\n\n")).into_bytes())
}
