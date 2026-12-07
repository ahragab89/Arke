//! Editing a Word document's text in the preview pane.
//!
//! Arke reads the document's own paragraphs (`arke_core::docx_edit`) and puts each one in a text
//! box; Save writes back only the paragraphs that changed, with a copy of the file as it was
//! beside it. Paragraphs holding a field, a picture or a tracked change stay as they are, and the
//! ones that can't be edited say why: nothing this pane does not understand is ever rewritten.
//!
//! Formatting is not offered: the text of a changed paragraph keeps its first run's look, and
//! everything else in the file (styles, tables, pictures, headers) is copied through untouched.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{AnyElement, ClickEvent, Context, Entity, SharedString, Window, div, prelude::*};
use rust_i18n::t;

use arke_core::docx_edit::{Docx, ReadOnly};

use super::pane::PreviewPane;
use crate::components::{Button, ButtonSize, ButtonVariant};
use crate::text_input::TextInput;
use crate::theme::{self, UiFont as _};

/// One document open for editing: what was read of it, and a text box per paragraph.
pub(crate) struct DocxEditor {
    /// The file being edited.
    pub(super) path: PathBuf,
    /// The package as it was read; a save writes through it. `None` when it could not be read.
    doc: Option<Arc<Docx>>,
    /// The paragraphs, in document order.
    rows: Vec<Row>,
    /// What the last save did, or why the document can't be edited.
    status: Option<SharedString>,
}

/// One paragraph on screen.
enum Row {
    /// A paragraph that can be edited, and the box holding its text.
    Field { ix: usize, input: Entity<TextInput> },
    /// A paragraph shown as it is, with why it can't be edited here.
    Fixed {
        text: SharedString,
        why: SharedString,
    },
    /// A paragraph Word wrote empty: a blank line, not a line of text to label.
    Gap,
}

/// Why a paragraph or a document can't be edited, in words.
fn reason(why: ReadOnly) -> SharedString {
    match why {
        ReadOnly::TrackedChanges => t!("preview.docx_tracked").into(),
        ReadOnly::NoRun => t!("preview.docx_no_run").into(),
        ReadOnly::Unsupported => t!("preview.docx_unsupported").into(),
    }
}

impl DocxEditor {
    /// Reads `path` for editing. A document that can't be read still opens, with the reason on
    /// screen: the button that got here promised nothing.
    pub(super) fn open(path: PathBuf, cx: &mut Context<PreviewPane>) -> Self {
        let mut editor = Self {
            path: path.clone(),
            doc: None,
            rows: Vec::new(),
            status: None,
        };
        match Docx::open(&path) {
            Ok(doc) => {
                editor.doc = Some(Arc::new(doc));
                editor.read(cx);
            }
            Err(why) => editor.status = Some(SharedString::from(why)),
        }
        editor
    }

    /// Lays the rows out from the document as read (again after a save).
    fn read(&mut self, cx: &mut Context<PreviewPane>) {
        self.rows.clear();
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let document_wide = doc.read_only();
        for (ix, paragraph) in doc.paragraphs().iter().enumerate() {
            match paragraph.read_only.or(document_wide) {
                None => {
                    let text = paragraph.text.clone();
                    let input = cx.new(|cx| {
                        // A box that keeps its keys: a letter typed into a paragraph is that
                        // letter, not the pane's shortcut for it.
                        let mut input = TextInput::new("", cx).key_stop();
                        input.set_text(text, cx);
                        input
                    });
                    self.rows.push(Row::Field { ix, input });
                }
                // A blank line stays a blank line: labelling every one of them would read worse
                // than the document does.
                Some(ReadOnly::NoRun) if paragraph.text.trim().is_empty() => {
                    self.rows.push(Row::Gap);
                }
                Some(why) => self.rows.push(Row::Fixed {
                    text: paragraph.text.clone().into(),
                    why: reason(why),
                }),
            }
        }
    }

    /// The text as it now stands, paragraph by paragraph.
    pub(super) fn edits(&self, cx: &Context<PreviewPane>) -> Vec<(usize, String)> {
        self.rows
            .iter()
            .filter_map(|row| match row {
                Row::Field { ix, input } => Some((*ix, input.read(cx).text().to_owned())),
                Row::Fixed { .. } | Row::Gap => None,
            })
            .collect()
    }

    /// Whether the document can be saved at all.
    pub(super) fn editable(&self) -> bool {
        self.doc.is_some() && !self.rows.is_empty()
    }

    /// The editor: Save and Cancel, what the last save did, then the paragraphs.
    pub(super) fn view(
        &self,
        scroll: &gpui::ScrollHandle,
        cx: &mut Context<PreviewPane>,
    ) -> AnyElement {
        let save = cx.listener(
            |pane: &mut PreviewPane, _: &ClickEvent, _: &mut Window, cx| {
                pane.save_docx_editor(cx);
            },
        );
        let cancel = cx.listener(
            |pane: &mut PreviewPane, _: &ClickEvent, _: &mut Window, cx| {
                pane.close_docx_editor(cx);
            },
        );
        let mut rows: Vec<AnyElement> = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            rows.push(match row {
                Row::Field { input, .. } => div().w_full().child(input.clone()).into_any_element(),
                Row::Gap => div().h(theme::s_8()).into_any_element(),
                Row::Fixed { text, why } => div()
                    .flex()
                    .items_start()
                    .gap(theme::s_8())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme::text_subtle())
                            .child(text.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_subtle())
                            .child(why.clone()),
                    )
                    .into_any_element(),
            });
        }
        div()
            .id("docx-editor")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .p(theme::s_12())
            .ui_font()
            .text_size(theme::fs_13())
            .flex()
            .flex_col()
            .gap(theme::s_6())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        Button::new("docx-save", t!("preview.docx_save").to_string())
                            .variant(ButtonVariant::Primary)
                            .size(ButtonSize::Small)
                            .icon(crate::assets::Icon::Check)
                            .disabled(!self.editable())
                            .on_click(save),
                    )
                    .child(
                        Button::new("docx-cancel", t!("preview.docx_cancel").to_string())
                            .variant(ButtonVariant::Standard)
                            .size(ButtonSize::Small)
                            .on_click(cancel),
                    )
                    .when_some(self.status.clone(), |bar, status| {
                        bar.child(
                            div()
                                .min_w_0()
                                .text_size(theme::fs_12())
                                .text_color(theme::text_subtle())
                                .child(status),
                        )
                    }),
            )
            .children(rows)
            .into_any_element()
    }
}

impl PreviewPane {
    /// Opens the Word document on screen for editing its text.
    pub(super) fn open_docx_editor(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        let path = preview.path.clone();
        self.editor = Some(DocxEditor::open(path, cx));
        self.previewer
            .scroll
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    }

    /// Leaves edit mode, keeping the file as it is on disk.
    pub(super) fn close_docx_editor(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        cx.notify();
    }

    /// Writes the paragraphs that changed back into the file, with a copy of the original beside
    /// it, then reads the result again so the next save replaces the new file's own text.
    pub(super) fn save_docx_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let Some(doc) = editor.doc.clone() else {
            return;
        };
        let edits = editor.edits(cx);
        match doc.save(&edits) {
            Ok(Some(backup)) => {
                let name = backup
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                editor.status = Some(SharedString::from(
                    t!("preview.docx_saved", name = name).into_owned(),
                ));
                match Docx::open(&editor.path) {
                    Ok(doc) => {
                        editor.doc = Some(Arc::new(doc));
                        editor.read(cx);
                    }
                    Err(why) => editor.status = Some(SharedString::from(why)),
                }
            }
            Ok(None) => editor.status = Some(t!("preview.docx_unchanged").into()),
            Err(why) => editor.status = Some(SharedString::from(why)),
        }
        cx.notify();
    }
}
