//! The ordered tree and sidebar projection, rebuilt when summaries or list options change.

use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use avcode_events::{ThreadId, ThreadSummary};
use gpui_kit::SharedString;

use crate::preferences::{Grouping, Preferences, Sort};
use crate::sidebar_status::{Rollup, Status};
use crate::{discovery, permission_mode};

pub(crate) mod agent;
mod branch;
pub(crate) mod counted;
mod summaries;
pub(crate) use summaries::Summaries;
mod families;
mod patch;
pub(crate) use families::{Families, Family, order as cohort_order};
pub(crate) use patch::waiting_change;
mod pitch;
pub(crate) use pitch::{Pitch, offsets, pitches, row_at};
mod text;
pub(crate) mod work;
pub(crate) mod working;
pub(crate) use text::{
    UNTITLED_AGENT, agent_title, count, recency, recency_changes_at, title, untitled,
};

type SortKey<'a> = (
    bool,
    (Reverse<u64>, Reverse<u64>),
    Reverse<u64>,
    &'a ThreadId,
);
const INDENT_DEPTH: usize = 4;

#[derive(Debug)]
pub(crate) struct ThreadRow {
    pub(crate) summary: Rc<ThreadSummary>,
    pub(crate) depth: usize,
    labels: OnceCell<RowLabels>,
    parent: Option<Rc<ThreadSummary>>,
    pub(crate) children_expanded: Option<bool>,
    pub(crate) child_needs_attention: bool,
    /// How many child threads it has, shown at the end of a parent's row.
    pub(crate) children: usize,
}

#[derive(Debug)]
pub(crate) struct RowLabels {
    pub(crate) title: SharedString,
    pub(crate) display_title: SharedString,
    pub(crate) detail: SharedString,
    pub(crate) description: SharedString,
    pub(crate) parent_label: Option<SharedString>,
    /// A delegated thread with a blank title: drawn in italics.
    pub(crate) untitled: bool,
}

#[derive(Default)]
pub(crate) struct Projection {
    pub(crate) threads: Vec<ThreadRow>,
    pub(crate) visible: Vec<Row>,
    pub(crate) positions: HashMap<ThreadId, usize>,
    pub(crate) folder_positions: HashMap<Option<String>, usize>,
    pub(crate) folders: HashMap<ThreadId, Option<String>>,
    pub(crate) hidden_by: HashMap<ThreadId, ThreadId>,
    /// Each visible row's layout, from its kind ([`pitches`]).
    pub(crate) pitches: Vec<Pitch>,
    /// The same as sizes for the virtual list (only the height is read).
    pub(crate) sizes: Rc<Vec<gpui_kit::Size<gpui_kit::Pixels>>>,
    /// What a summary change needs to patch one row ([`patch`]).
    places: patch::Places,
}

pub(crate) enum Row {
    Folder(FolderRow),
    Thread(usize),
}

pub(crate) struct FolderRow {
    pub(crate) key: Option<String>,
    pub(crate) name: SharedString,
    pub(crate) context: Option<SharedString>,
    pub(crate) collapsed: bool,
    pub(crate) totals: Rollup,
}

impl Projection {
    pub(crate) fn build(threads: &Summaries, prefs: &Preferences, archived: bool) -> Self {
        let mut ordered: Vec<_> = threads
            .values()
            .filter(|thread| thread.archived == archived)
            .collect();
        ordered.sort_unstable_by(|left, right| {
            sort_key(left, prefs.sort).cmp(&sort_key(right, prefs.sort))
        });
        let (tree, roots) = ordered_tree(&ordered);
        work::rebuilt();
        let mut projection = Self {
            places: patch::Places::new(&roots, prefs.sort, archived),
            ..Self::default()
        };
        if prefs.grouping == Grouping::Flat {
            projection.add_threads(tree, true, threads, prefs);
        } else {
            projection.add_folders(tree, prefs, threads);
        }
        projection.pitches = pitches(&projection.kinds());
        projection.sizes = Rc::new(
            projection
                .pitches
                .iter()
                .map(|pitch| gpui_kit::size(gpui_kit::px(1.), pitch.height()))
                .collect(),
        );
        projection
    }

    fn add_folders(&mut self, tree: Vec<TreeEntry<'_>>, prefs: &Preferences, threads: &Summaries) {
        let mut groups = Vec::<(Option<String>, Vec<_>)>::new();
        let mut positions = HashMap::new();
        for entry in tree {
            let index = *positions.entry(entry.folder.clone()).or_insert_with(|| {
                groups.push((entry.folder.clone(), Vec::new()));
                groups.len() - 1
            });
            groups[index].1.push(entry);
        }
        let mut names = HashMap::new();
        for (folder, _) in &groups {
            if let Some(path) = folder.as_deref() {
                *names.entry(text::folder_name(path).to_owned()).or_insert(0) += 1usize;
            }
        }
        for (key, entries) in groups {
            let name = key
                .as_deref()
                .map_or("No working folder", text::folder_name);
            let context = key
                .as_deref()
                .filter(|_| names.get(name).copied().unwrap_or(0) > 1);
            let collapsed = prefs.collapsed.contains(&key);
            let mut totals =
                Rollup::from_threads(entries.iter().map(|entry| entry.thread.as_ref()));
            // A folder counts its own threads; delegated children are part
            // of their parent's line, as the design counts them.
            totals.threads = entries.iter().filter(|entry| entry.depth == 0).count();
            self.places.statuses.insert(
                key.clone(),
                patch::tally(entries.iter().map(|entry| entry.thread.as_ref())),
            );
            self.folder_positions
                .insert(key.clone(), self.visible.len());
            self.visible.push(Row::Folder(FolderRow {
                name: text::bounded(name, 80).into(),
                context: context.map(text::folder_context).map(Into::into),
                key: key.clone(),
                collapsed,
                totals,
            }));
            for entry in &entries {
                self.folders
                    .insert(entry.thread.info.id.clone(), key.clone());
            }
            self.add_threads(entries, !collapsed, threads, prefs);
        }
    }

    fn add_threads(
        &mut self,
        entries: Vec<TreeEntry<'_>>,
        visible: bool,
        threads: &Summaries,
        prefs: &Preferences,
    ) {
        let mut collapsed: Option<(usize, usize)> = None;
        let mut rows_of = HashMap::<&ThreadId, usize>::new();
        for entry in entries {
            let id = &entry.thread.info.id;
            if let Some(&parent) = entry
                .thread
                .info
                .parent
                .as_ref()
                .and_then(|p| rows_of.get(p))
                && let Some(parent) = self.threads.get_mut(parent)
            {
                parent.children += 1;
            }
            rows_of.insert(id, self.threads.len());
            if entry.rooted {
                self.places.rows.insert(id.clone(), self.threads.len());
            }
            if collapsed.is_some_and(|(depth, _)| entry.depth <= depth) {
                collapsed = None;
            }
            let parent = entry
                .thread
                .info
                .parent
                .as_ref()
                .and_then(|id| threads.get(id));
            let mut row = ThreadRow::new(entry.thread, entry.depth, parent);
            row.children_expanded = entry
                .has_children
                .then(|| !prefs.collapsed_parents.contains(id));
            if let Some((_, index)) = collapsed {
                let parent = &mut self.threads[index];
                parent.child_needs_attention |= Status::of(entry.thread) == Status::Waiting;
                self.hidden_by
                    .insert(id.clone(), parent.summary.info.id.clone());
            } else {
                if visible {
                    self.positions.insert(id.clone(), self.visible.len());
                    self.visible.push(Row::Thread(self.threads.len()));
                }
                if row.children_expanded == Some(false) {
                    collapsed = Some((entry.depth, self.threads.len()));
                }
            }
            self.threads.push(row);
        }
    }
}

impl ThreadRow {
    fn new(thread: &Rc<ThreadSummary>, depth: usize, parent: Option<&Rc<ThreadSummary>>) -> Self {
        Self {
            summary: thread.clone(),
            depth,
            labels: OnceCell::new(),
            parent: parent.filter(|_| depth > INDENT_DEPTH).cloned(),
            children_expanded: None,
            child_needs_attention: false,
            children: 0,
        }
    }

    pub(crate) fn labels(&self) -> &RowLabels {
        self.labels
            .get_or_init(|| RowLabels::new(&self.summary, self.parent.as_deref()))
    }

    pub(crate) fn indent(&self) -> usize {
        self.depth.min(INDENT_DEPTH)
    }
}

impl RowLabels {
    fn new(thread: &ThreadSummary, parent: Option<&ThreadSummary>) -> Self {
        let name = title(thread);
        let harness = discovery::label(&thread.info.driver);
        let mode = permission_mode::label(thread.permission_mode);
        let detail = format!("{harness} · {mode}");
        let folder = thread.working_directory.as_deref();
        let mut description = format!("{name}\n{harness} · {mode}");
        if let Some(model) = thread.model.as_ref().filter(|model| !model.is_empty()) {
            description.push_str(" · ");
            description.push_str(model);
        }
        if let Some(path) = folder {
            description.push('\n');
            description.push_str(path);
        }
        let parent_label =
            parent.map(|parent| format!("Parent: {}", text::bounded(&title(parent), 80)));
        if let Some(label) = &parent_label {
            description.push('\n');
            description.push_str(label);
        }
        Self {
            display_title: text::bounded(&name, 80).into(),
            title: name.into(),
            detail: detail.into(),
            description: description.into(),
            parent_label: parent_label.map(Into::into),
            untitled: untitled(thread),
        }
    }
}

pub(crate) fn activity_key(thread: &ThreadSummary) -> (Reverse<u64>, Reverse<u64>) {
    (
        Reverse(thread.activity_order),
        Reverse(thread.updated_at_ms),
    )
}

fn sort_key(thread: &ThreadSummary, sort: Sort) -> SortKey<'_> {
    let primary = match sort {
        Sort::Activity => activity_key(thread),
        Sort::Created => (Reverse(0), Reverse(thread.created_at_ms)),
    };
    (
        !thread.pinned,
        primary,
        Reverse(thread.created_at_ms),
        &thread.info.id,
    )
}

struct TreeEntry<'a> {
    thread: &'a Rc<ThreadSummary>,
    depth: usize,
    folder: Option<String>,
    has_children: bool,
    /// Under a top-level thread, not in a parent cycle.
    rooted: bool,
}

/// The tree in list order, and its top-level threads in that order.
fn ordered_tree<'a>(
    threads: &[&'a Rc<ThreadSummary>],
) -> (Vec<TreeEntry<'a>>, Vec<&'a Rc<ThreadSummary>>) {
    let known: HashSet<_> = threads.iter().map(|thread| &thread.info.id).collect();
    let mut children = HashMap::<_, Vec<_>>::new();
    for &thread in threads {
        let parent = thread.info.parent.as_ref().filter(|id| known.contains(id));
        children.entry(parent).or_default().push(thread);
    }
    // Top-level threads keep the list's sort; a parent's children follow
    // the one order of a cohort, as the well and the Agents shelf show it.
    for (parent, branch) in &mut children {
        if parent.is_some() {
            branch.sort_by(|left, right| cohort_order(left, right));
        }
    }
    let mut tree = Vec::with_capacity(threads.len());
    let mut visited = HashSet::new();
    let roots: Vec<_> = children.get(&None).into_iter().flatten().copied().collect();
    // Threads in a parent cycle have no top-level thread: each cycle comes
    // in from its member first in the list's sort.
    for (rooted, &root) in roots
        .iter()
        .map(|root| (true, root))
        .chain(threads.iter().map(|thread| (false, thread)))
    {
        if visited.contains(&root.info.id) {
            continue;
        }
        let folder = root
            .working_directory
            .as_ref()
            .filter(|path| Path::new(path).is_absolute())
            .cloned();
        let mut stack = vec![(root, 0)];
        while let Some((thread, depth)) = stack.pop() {
            if !visited.insert(&thread.info.id) {
                continue;
            }
            let branch = children.get(&Some(&thread.info.id));
            tree.push(TreeEntry {
                thread,
                depth,
                folder: folder.clone(),
                has_children: branch.is_some(),
                rooted,
            });
            if let Some(branch) = branch {
                stack.extend(branch.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
    }
    (tree, roots)
}

pub(crate) fn move_cursor(current: Option<usize>, count: usize, step: i32) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match current {
        Some(index) => index.saturating_add_signed(step as isize).min(last),
        None if step < 0 => last,
        None => 0,
    })
}

#[cfg(test)]
mod tests;
