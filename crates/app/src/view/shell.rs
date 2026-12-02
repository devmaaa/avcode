//! Workspace navigation and the projection consumed by the sidebar.

mod actions;
pub(in crate::view) use actions::UNCONFIRMED as UNCONFIRMED_DELETION;
mod attention;
mod attention_order;
pub(super) mod clock;
pub(super) mod critical_save;
mod dir_browser;
mod dir_picker;
mod folders;
mod history;
mod keys;
mod presentation;
mod question_previews;
mod settings_modal;
mod switcher;
mod switcher_card;
mod switcher_view;

use std::time::{SystemTime, UNIX_EPOCH};
use std::{collections::HashSet, rc::Rc};

use avcode_events::{Command, Seq, ThreadId, ThreadSummary};
use gpui_kit::*;

use super::WorkspaceView;
use crate::data::PreferenceFile;
use crate::preferences;
use crate::theme;
use crate::thread_index::working::Working;
use crate::thread_index::{Families, Projection, Row, Summaries, move_cursor};

use actions::ThreadActions;
use history::{Direction, History};
use switcher_view::Switcher;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Threads,
    Archived,
    Attention,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum RowKey {
    Folder(Option<String>),
    Thread(ThreadId),
}

/// What a summary did to the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applied {
    /// Nothing new.
    Same,
    /// Patched into its row: the tree and the order are as they were.
    Patched,
    /// The projection needs a rebuild.
    Changed,
}

enum Change {
    Page(Page),
    Cursor(Option<RowKey>),
    Resize(Option<u16>),
    Select(ThreadId),
    Read(ThreadId, Seq),
}

pub(super) struct Shell {
    pub(super) preferences: PreferenceFile,
    pub(super) summaries: Summaries,
    /// Delegated children by parent, kept with `summaries`.
    pub(super) families: Families,
    /// Threads at work under each thread, kept with `summaries`.
    pub(super) working: Working,
    pub(super) deleted: HashSet<ThreadId>,
    pub(super) attention: attention_order::Order,
    question_previews: question_previews::Previews,
    pub(super) rows: Rc<Projection>,
    pub(super) loaded: bool,
    pub(super) page: Page,
    pub(super) focus: FocusHandle,
    pub(super) attention_focus: FocusHandle,
    /// Inside the list's header line, so its tools show while focused.
    pub(super) header_focus: FocusHandle,
    pub(super) scroll: base::VirtualListScrollHandle,
    pub(super) cursor: Option<RowKey>,
    pub(super) resize_width: Option<u16>,
    pub(super) attention_count: usize,
    pub(super) notice: Option<SharedString>,
    pub(super) waiting_modes: std::collections::HashMap<ThreadId, avcode_events::PermissionMode>,
    folders: folders::Folders,
    /// The window's clocks ([`clock`]).
    pub(super) clock: clock::Clock,
    pub(super) history: History,
    read: Option<(ThreadId, Seq)>,
    switcher: Option<Switcher>,
    dir_picker: Option<dir_picker::DirPicker>,
    settings_modal: Option<settings_modal::SettingsTab>,
    settings_scroll: ScrollHandle,
    actions: Option<ThreadActions>,
    /// A change that decides what runs, shown while it is being saved.
    pub(super) critical: Option<critical_save::CriticalSave>,
    /// Deletions confirmed and not yet answered.
    pub(super) deletions: actions::pending_delete::Deletions,
    /// Tells the person when a preferences save fails ([`presentation`]).
    preference_failures: Option<Task<()>>,
}

impl Shell {
    pub(in crate::view) fn settings_open(&self) -> bool {
        self.settings_modal.is_some()
    }

    pub(super) fn connection_lost(&mut self) {
        if let Some(ThreadActions::Rename { pending, .. }) = &mut self.actions {
            *pending = None;
        }
    }

    pub(super) fn new(preferences: PreferenceFile, cx: &mut App) -> Self {
        Self {
            preferences,
            summaries: Summaries::new(),
            families: Families::default(),
            working: Working::default(),
            deleted: HashSet::new(),
            attention: attention_order::Order::default(),
            question_previews: question_previews::Previews::default(),
            rows: Rc::default(),
            loaded: false,
            page: Page::Threads,
            focus: cx.focus_handle(),
            attention_focus: cx.focus_handle(),
            header_focus: cx.focus_handle(),
            scroll: base::VirtualListScrollHandle::new(),
            cursor: None,
            resize_width: None,
            attention_count: 0,
            notice: None,
            waiting_modes: Default::default(),
            folders: folders::Folders::default(),
            clock: clock::Clock::new(Rc::new(now_ms)),
            history: History::default(),
            read: None,
            switcher: None,
            dir_picker: None,
            settings_modal: None,
            settings_scroll: ScrollHandle::new(),
            actions: None,
            preference_failures: None,
            deletions: Default::default(),
            critical: None,
        }
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::Page(page) => {
                self.page = page;
                self.cursor = None;
                self.scroll = base::VirtualListScrollHandle::new();
                self.rebuild();
            }
            Change::Cursor(cursor) => self.cursor = cursor,
            Change::Resize(width) => self.resize_width = width,
            Change::Select(thread) => {
                self.history.visit(&thread);
                let cursor = self.rows.hidden_by.get(&thread).unwrap_or(&thread);
                self.cursor = Some(RowKey::Thread(cursor.clone()));
                self.read = None;
                self.preference(preferences::Change::Selected(Some(thread)));
            }
            Change::Read(thread, through) => self.read = Some((thread, through)),
        }
    }

    pub(super) fn rebuild(&mut self) {
        // Keep the row at the top of the list where it is when rows above it
        // come and go: find it by position, then put it back at the same
        // distance from the top.
        let offset = -self.scroll.offset().y;
        let (tops, _) = crate::thread_index::offsets(&self.rows.pitches);
        let top = crate::thread_index::row_at(&self.rows.pitches, offset).unwrap_or(0);
        let inside = tops.get(top).map_or(px(0.), |start| offset - *start);
        let anchor = if offset > px(0.) {
            self.key_at(top)
        } else {
            None
        };
        self.rows = Rc::new(Projection::build(
            &self.summaries,
            &self.preferences.value,
            self.page == Page::Archived,
        ));
        if let Some(index) = anchor.as_ref().and_then(|key| self.cursor_index(key))
            && index != top
        {
            let (tops, _) = crate::thread_index::offsets(&self.rows.pitches);
            if let Some(start) = tops.get(index) {
                let x = self.scroll.offset().x;
                self.scroll.set_offset(point(x, -(*start + inside)));
            }
        }
        self.attention_count = self
            .summaries
            .values()
            .map(|thread| crate::sidebar_status::waiting_count(thread))
            .sum();
    }

    /// Takes a new or changed summary; a change that leaves the sidebar's
    /// tree and order as they are is patched into its row.
    pub(super) fn apply_summary(&mut self, summary: ThreadSummary) -> Applied {
        let id = &summary.info.id;
        if self.deleted.contains(id)
            || self
                .summaries
                .get(id)
                .is_some_and(|known| **known == summary)
        {
            return Applied::Same;
        }
        let summary = Rc::new(summary);
        self.attention
            .observe(&summary, self.page == Page::Attention);
        self.families.observe(&summary);
        let known = self.summaries.get(&summary.info.id).cloned();
        self.working
            .observe(known.as_deref(), &summary, &self.summaries);
        let previous = self
            .summaries
            .insert(summary.info.id.clone(), Rc::clone(&summary));
        let patched = previous.is_some_and(|previous| {
            Rc::get_mut(&mut self.rows).is_some_and(|rows| rows.patch(&previous, &summary)) && {
                let change = crate::thread_index::waiting_change(&previous, &summary);
                self.attention_count = self.attention_count.saturating_add_signed(change);
                true
            }
        });
        if patched {
            Applied::Patched
        } else {
            Applied::Changed
        }
    }

    pub(super) fn preference(&mut self, change: preferences::Change) {
        let rebuild = matches!(
            change,
            preferences::Change::Grouping(_)
                | preferences::Change::Sort(_)
                | preferences::Change::ToggleFolder(_)
                | preferences::Change::ToggleChildren(_)
        );
        // A change that decides what runs is pending until written.
        let critical = change.critical();
        if self.preferences.value.apply(change) {
            match critical {
                Some(field) => self.preferences.save_critical(field),
                None => self.preferences.save(),
            }
            if rebuild {
                self.rebuild();
            }
        }
    }

    pub(super) fn cursor_index(&self, cursor: &RowKey) -> Option<usize> {
        match cursor {
            RowKey::Thread(id) => self.rows.positions.get(id).copied(),
            RowKey::Folder(key) => self.rows.folder_positions.get(key).copied(),
        }
    }

    fn key_at(&self, index: usize) -> Option<RowKey> {
        match self.rows.visible.get(index)? {
            Row::Folder(folder) => Some(RowKey::Folder(folder.key.clone())),
            Row::Thread(index) => Some(RowKey::Thread(
                self.rows.threads.get(*index)?.summary.info.id.clone(),
            )),
        }
    }
}

impl WorkspaceView {
    pub(super) fn shell_captures_text(&self) -> bool {
        self.shell.switcher.is_some()
            || self.shell.dir_picker.is_some()
            || self.shell.settings_modal.is_some()
            || self.shell.actions.is_some()
            || self.shell.page == Page::Attention
    }

    pub(super) fn dismiss_shell_notice(&mut self, cx: &mut Context<Self>) {
        self.shell.notice = None;
        cx.notify();
    }

    pub(super) fn thread_selected(&mut self, id: &ThreadId, cx: &mut Context<Self>) {
        if !self.renaming(id) {
            self.shell.actions = None;
        }
        let page = if self.summary(id).is_some_and(|thread| thread.archived) {
            Page::Archived
        } else {
            Page::Threads
        };
        if self.shell.page != page {
            self.shell.apply(Change::Page(page));
        }
        self.shell.apply(Change::Select(id.clone()));
        self.reveal_cursor();
        cx.notify();
    }

    pub(super) fn restore_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.shell.preferences.value.last_thread.clone() else {
            return;
        };
        if self.summary(&id).is_none() {
            self.shell.preference(preferences::Change::Selected(None));
            return;
        }
        if self.active.is_none() && self.new_thread.draft.is_none() {
            self.select_thread(&id, window, cx);
        }
    }

    pub(super) fn remove_thread(&mut self, id: &ThreadId) -> bool {
        self.shell.deleted.insert(id.clone());
        self.shell.attention.remove_thread(id);
        if let Some(gone) = self.shell.summaries.remove(id) {
            self.shell.working.forget(&gone, &self.shell.summaries);
        }
        self.shell.families.forget(id);
        self.shell.waiting_modes.remove(id);
        self.shell.history.remove(id);
        self.loaded_threads.forget(id);
        self.shell
            .preference(preferences::Change::ForgetChildren(id.clone()));
        self.unload_tab(id);
        // The thread's text is never erased with it: a draft left in its
        // composer (saved when the deletion was confirmed, or restored
        // from disk meanwhile) is kept in the recovery slot.
        self.conversation.drafts.keep_for_recovery(id);
        self.shell.deletions.deleted(id);
        let was_active = self.active.as_ref() == Some(id);
        if was_active {
            self.active = None;
        }
        if self.shell.preferences.value.last_thread.as_ref() == Some(id) {
            self.shell.preference(preferences::Change::Selected(None));
        }
        self.remove_thread_actions(id) || was_active
    }

    pub(super) fn deleted_cursor_position(&self, id: &ThreadId) -> Option<usize> {
        match self.shell.cursor.as_ref()? {
            RowKey::Thread(cursor) if cursor == id => self.shell.rows.positions.get(id).copied(),
            _ => None,
        }
    }

    pub(super) fn recover_deleted_cursor(&mut self, position: usize) {
        let rows = &self.shell.rows.visible;
        let (before, after) = rows.split_at(position.min(rows.len()));
        let next = after
            .iter()
            .chain(before.iter().rev())
            .filter_map(thread_row_index)
            .filter_map(|index| self.shell.rows.threads.get(index))
            .map(|row| &row.summary.info.id)
            .find(|id| self.shell.summaries.contains_key(id))
            .map(|id| RowKey::Thread(id.clone()));
        self.shell.apply(Change::Cursor(next));
    }

    pub(super) fn recover_sidebar_focus(
        &mut self,
        cursor_changed: bool,
        lost_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (lost_focus && !self.shell_captures_text() && self.new_thread.draft.is_none())
            || (cursor_changed && self.shell.focus.is_focused(window))
        {
            self.focus_sidebar(window, cx);
        }
    }

    pub(super) fn mark_active_read(&mut self, window: &Window) {
        if self.shell_captures_text()
            || self.new_thread.draft.is_some()
            || !window.is_window_active()
        {
            return;
        }
        let Some((id, through)) = self.readable_attention() else {
            return;
        };
        if self
            .shell
            .read
            .as_ref()
            .is_some_and(|(thread, read)| thread == &id && *read >= through)
        {
            return;
        }
        if self.send_command(Command::MarkThreadRead {
            thread: id.clone(),
            through,
            request: None,
        }) {
            self.shell.apply(Change::Read(id, through));
        }
    }

    fn readable_attention(&self) -> Option<(ThreadId, Seq)> {
        let id = self.active.as_ref()?;
        let thread = self.summary(id).filter(|thread| thread.unread)?;
        let through = thread.last_attention_seq?;
        let tab = self.tabs.get(self.active_index()?)?;
        if !tab.list.is_following_tail() && tab.list.is_scrolled_to_end() != Some(true) {
            return None;
        }
        let seen = tab.copy.borrow().last_seq()?;
        (through <= seen).then(|| (id.clone(), seen))
    }

    pub(in crate::view) fn open_page(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .new_thread
            .draft
            .as_ref()
            .is_some_and(crate::new_thread::Draft::busy)
        {
            return;
        }
        self.persist_first_editor(window, cx);
        self.park_draft_preview(window, cx);
        self.try_save_drafts(window, cx);
        self.leave_new_thread();
        self.shell.actions = None;
        self.shell.apply(Change::Page(page));
        if page == Page::Attention {
            self.load_attention_reviews(cx);
            self.shell.attention_focus.focus(window, cx);
        } else {
            if let Some(index) = self.active_index() {
                self.recover_thread(index);
            }
            self.focus_sidebar(window, cx);
        }
        cx.notify();
    }

    pub(in crate::view) fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shell.preferences.value.sidebar_visible {
            self.shell.preference(preferences::Change::ToggleSidebar);
        }
        if self
            .shell
            .cursor
            .as_ref()
            .and_then(|key| self.shell.cursor_index(key))
            .is_none()
        {
            let first = self.shell.key_at(0);
            self.shell.apply(Change::Cursor(first));
        }
        self.shell.focus.focus(window, cx);
        self.reveal_cursor();
        cx.notify();
    }

    pub(in crate::view) fn move_sidebar(&mut self, step: i32, cx: &mut Context<Self>) {
        let current = self
            .shell
            .cursor
            .as_ref()
            .and_then(|key| self.shell.cursor_index(key));
        let next = move_cursor(current, self.shell.rows.visible.len(), step)
            .and_then(|index| self.shell.key_at(index));
        self.shell.apply(Change::Cursor(next));
        self.reveal_cursor();
        cx.notify();
    }

    fn reveal_cursor(&self) {
        if let Some(index) = self
            .shell
            .cursor
            .as_ref()
            .and_then(|key| self.shell.cursor_index(key))
        {
            self.shell
                .scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    pub(in crate::view) fn activate_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.shell.cursor.clone() {
            Some(RowKey::Folder(folder)) => self.toggle_folder(folder, window, cx),
            Some(RowKey::Thread(id)) => self.select_thread(&id, window, cx),
            None => {}
        }
    }

    pub(in crate::view) fn toggle_folder(
        &mut self,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shell
            .apply(Change::Cursor(Some(RowKey::Folder(folder.clone()))));
        self.change_preference(preferences::Change::ToggleFolder(folder), window, cx);
        self.reveal_cursor();
    }

    pub(in crate::view) fn toggle_children(&mut self, parent: &ThreadId, cx: &mut Context<Self>) {
        self.shell
            .preference(preferences::Change::ToggleChildren(parent.clone()));
        if matches!(&self.shell.cursor, Some(RowKey::Thread(id))
            if self.shell.rows.hidden_by.get(id) == Some(parent))
        {
            self.shell
                .apply(Change::Cursor(Some(RowKey::Thread(parent.clone()))));
        }
        self.reveal_cursor();
        cx.notify();
    }

    pub(in crate::view) fn resize_sidebar(
        &mut self,
        position: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let width = theme::sidebar_width(
            Some((f32::from(position).round() as u16).max(preferences::MIN_WIDTH)),
            window.viewport_size().width,
        );
        self.shell
            .apply(Change::Resize(Some(f32::from(width).round() as u16)));
        cx.notify();
    }

    pub(in crate::view) fn finish_sidebar_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(width) = self.shell.resize_width {
            self.shell
                .preference(preferences::Change::SidebarWidth(width));
            self.shell.apply(Change::Resize(None));
            cx.notify();
        }
    }

    fn navigate(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .new_thread
            .draft
            .as_ref()
            .is_some_and(crate::new_thread::Draft::busy)
        {
            return;
        }
        if let Some(id) = self.shell.history.step(direction) {
            self.select_thread(&id, window, cx);
        }
    }
}

fn thread_row_index(row: &Row) -> Option<usize> {
    match row {
        Row::Thread(index) => Some(*index),
        Row::Folder(_) => None,
    }
}

pub(in crate::view) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
