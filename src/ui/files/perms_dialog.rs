//! The permissions dialog of the file panel: an octal field and a grid of
//! checkboxes that follow each other, the symbolic form, owner and group, and
//! the options for folders.
//!
//! The rules are in `transfer::perms`. This file only draws them and collects
//! an [`AttrChange`]; the panel (`files/mod.rs`) knows the selected files and
//! applies the change. With several files selected, bits and owners that differ
//! stay undecided until the user sets them, and undecided ones are not changed.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Div, Entity, Hsla, IntoElement, ParentElement,
    Render, Styled, Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::select::Select;
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, WindowExt as _,
};
use rust_i18n::t;

use crate::transfer::perms::{self, Accounts, PermState, Recurse, SETGID, SETUID, STICKY, Tri};
use crate::transfer::remote::AttrChange;
use crate::ui::connection_editor::{Choice, ChoiceSelect, choice_select};

/// What the dialog is opened on.
pub struct PermsTarget {
    /// Permission bits of the selection (mixed where they differ).
    pub state: PermState,
    /// Current owner and group of the selection, as text (`None`: they
    /// differ or are unknown).
    pub owner: Option<String>,
    pub group: Option<String>,
    /// Owner and group can change (SFTP).
    pub can_owner: bool,
    /// Something selected is a folder and the backend can walk it (SFTP).
    pub can_recurse: bool,
    /// Something selected is a link (it is skipped).
    pub has_link: bool,
    /// The server reported no permissions for anything selected (FTP).
    pub unknown: bool,
}

/// Asks the panel to read the account lists again.
type Refresh = Box<dyn Fn(&mut Window, &mut App)>;

/// The content of the dialog.
pub struct PermsEditor {
    target: PermsTarget,
    /// The bits as set at the moment; starts as `target.state`.
    state: PermState,
    octal: Entity<InputState>,
    /// The octal field holds something that is not a valid mode.
    octal_bad: bool,
    /// Permissions are unknown and nothing was entered yet: the boxes show
    /// unticked, the first click or typed mode starts from `000`.
    unknown: bool,
    /// Set while the octal field is filled from the checkboxes. Its change
    /// event must not be taken for typing then.
    syncing: bool,
    /// Users and groups of the server. `None` while they are being read, or if
    /// that was not possible.
    accounts: Option<Arc<Accounts>>,
    loading_accounts: bool,
    /// Choice from the account list, with "keep" as the first entry.
    owner: ChoiceSelect<Option<u32>>,
    group: ChoiceSelect<Option<u32>>,
    /// Typed number, used when the server has no readable account list.
    owner_num: Entity<InputState>,
    group_num: Entity<InputState>,
    /// Also change what is inside the selected folders.
    recursive: bool,
    recurse: Recurse,
    /// Why Apply did not go through.
    pub error: Option<String>,
    /// Asks the panel to read the account lists again.
    on_refresh: Refresh,
    _subs: Vec<Subscription>,
}

/// Rows of the grid: label and how far their three bits are shifted to the
/// left.
const WHO: [(&str, u32); 3] = [
    ("files.perms.owner", 6),
    ("files.perms.group", 3),
    ("files.perms.others", 0),
];
/// Columns of the grid: label and bit, before the shift of the row.
const WHAT: [(&str, u32); 3] = [
    ("files.perms.read", 4),
    ("files.perms.write", 2),
    ("files.perms.execute", 1),
];

/// Entries of an owner or group dropdown: the label and the numeric id, `None`
/// for "keep".
type AccountChoices = Vec<Choice<Option<u32>>>;

/// "Keep" followed by every account. `keep` is the current owner or group,
/// shown in that first entry.
fn account_choices(list: Option<&[perms::Account]>, keep: &Option<String>) -> AccountChoices {
    let keep_label = match keep {
        Some(k) => t!("files.perms.keep", current = k),
        None => t!("files.perms.keep_mixed"),
    };
    let mut out = vec![Choice {
        label: keep_label.to_string().into(),
        value: None,
    }];
    out.extend(list.unwrap_or_default().iter().map(|a| Choice {
        label: format!("{} ({})", a.name, a.id).into(),
        value: Some(a.id),
    }));
    out
}

/// Dropdown entries for the owner and for the group.
fn owner_choices(
    accounts: Option<&Accounts>,
    target: &PermsTarget,
) -> (AccountChoices, AccountChoices) {
    (
        account_choices(accounts.map(|a| a.users.as_slice()), &target.owner),
        account_choices(accounts.map(|a| a.groups.as_slice()), &target.group),
    )
}

impl PermsEditor {
    /// Prepares the dialog for `target`. `on_refresh` is called by the Refresh
    /// button.
    pub fn new(
        target: PermsTarget,
        accounts: Option<Arc<Accounts>>,
        on_refresh: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = target.state;
        let placeholder = if target.unknown {
            t!("files.perms.octal_example")
        } else {
            t!("files.perms.octal_mixed")
        };
        let octal = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder.to_string())
                .default_value(state.octal().unwrap_or_default())
        });
        let subs = vec![
            cx.subscribe_in(&octal, window, |this, input, ev: &InputEvent, _, cx| {
                if this.syncing || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let text = input.read(cx).value().to_string();
                match perms::parse_octal(&text) {
                    Some(mode) => {
                        this.state = PermState::exact(mode);
                        this.octal_bad = false;
                        this.unknown = false;
                    }
                    // Empty with mixed bits: nothing decided yet.
                    None => this.octal_bad = !(text.trim().is_empty() && this.state.mixed != 0),
                }
                cx.notify();
            }),
        ];
        let (users, groups) = owner_choices(accounts.as_deref(), &target);
        let owner = choice_select(users, &None, window, cx);
        let group = choice_select(groups, &None, window, cx);
        let num = |window: &mut Window, cx: &mut Context<Self>, hint: String| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let owner_num = num(window, cx, t!("files.perms.uid_hint").to_string());
        let group_num = num(window, cx, t!("files.perms.gid_hint").to_string());
        Self {
            unknown: target.unknown,
            target,
            state,
            octal,
            octal_bad: false,
            syncing: false,
            loading_accounts: accounts.is_none(),
            accounts,
            owner,
            group,
            owner_num,
            group_num,
            recursive: false,
            recurse: Recurse::default(),
            error: None,
            on_refresh: Box::new(on_refresh),
            _subs: subs,
        }
    }

    /// Takes over account lists that the panel has read, the first time or
    /// after Refresh. Both dropdowns go back to "keep".
    pub fn set_accounts(
        &mut self,
        accounts: Option<Arc<Accounts>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (users, groups) = owner_choices(accounts.as_deref(), &self.target);
        self.owner.update(cx, |s, cx| {
            s.set_items(users, window, cx);
            s.set_selected_value(&None, window, cx);
        });
        self.group.update(cx, |s, cx| {
            s.set_items(groups, window, cx);
            s.set_selected_value(&None, window, cx);
        });
        self.accounts = accounts;
        self.loading_accounts = false;
        cx.notify();
    }

    /// A checkbox was clicked: sets `bit` and writes the result into the octal
    /// field.
    fn set_bit(&mut self, bit: u32, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.unknown) {
            // What the boxes showed (all off) is now the mode.
            self.state = PermState::exact(0);
        }
        self.state.set(bit, on);
        self.octal_bad = false;
        let text = self.state.octal().unwrap_or_default();
        self.syncing = true;
        self.octal.update(cx, |s, cx| s.set_value(text, window, cx));
        self.syncing = false;
        cx.notify();
    }

    /// What Apply should change, or the text of the first mistake. Bits, owner
    /// and group that were left alone are `None`. With "recursive" the bits are
    /// always set, as the content of the folders may have others.
    pub fn collect(&self, cx: &App) -> Result<AttrChange, String> {
        if self.octal_bad {
            let text = self.octal.read(cx).value().to_string();
            return Err(t!("files.bad_mode", mode = text).to_string());
        }
        // The dropdown if there is a list, otherwise the typed number.
        let id = |select: &ChoiceSelect<Option<u32>>,
                  num: &Entity<InputState>,
                  list_empty: bool|
         -> Result<Option<u32>, String> {
            if !list_empty {
                return Ok(select.read(cx).selected_value().copied().flatten());
            }
            let text = num.read(cx).value().trim().to_string();
            if text.is_empty() {
                return Ok(None);
            }
            text.parse::<u32>()
                .map(Some)
                .map_err(|_| t!("files.perms.bad_id", id = text).to_string())
        };
        let (no_users, no_groups) = self.lists_empty();
        let (uid, gid) = if self.target.can_owner {
            (
                id(&self.owner, &self.owner_num, no_users)?,
                id(&self.group, &self.group_num, no_groups)?,
            )
        } else {
            (None, None)
        };
        let recurse = (self.target.can_recurse && self.recursive).then_some(self.recurse);
        Ok(AttrChange {
            perms: (self.state != self.target.state || recurse.is_some()).then_some(self.state),
            uid,
            gid,
            recurse,
        })
    }

    /// Whether the list of users and the list of groups are empty.
    fn lists_empty(&self) -> (bool, bool) {
        match &self.accounts {
            Some(a) => (a.users.is_empty(), a.groups.is_empty()),
            None => (true, true),
        }
    }

    /// The checkbox for `bit`. It is shown as undecided if the selected files
    /// differ there.
    fn checkbox(
        &self,
        id: impl Into<gpui::ElementId>,
        bit: u32,
        label: String,
        cx: &mut Context<Self>,
    ) -> Checkbox {
        let tri = if self.unknown {
            Tri::Off
        } else {
            self.state.tri(bit)
        };
        Checkbox::new(id)
            .accessibility_label(label)
            .checked(tri == Tri::On)
            .indeterminate(tri == Tri::Mixed)
            .on_click(
                cx.listener(move |this, on: &bool, window, cx| this.set_bit(bit, *on, window, cx)),
            )
    }
}

/// Opens the dialog around `editor`. `apply` runs on Apply; the dialog
/// closes when it returns true.
pub fn open(
    title: String,
    editor: WeakEntity<PermsEditor>,
    apply: Rc<dyn Fn(&mut App) -> bool>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let apply = apply.clone();
        dialog
            .title(title.clone())
            .w(px(520.))
            // The theme background is cleared for Mica.
            .bg(cx.theme().popover)
            .children(editor.upgrade())
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("perms-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("perms-apply")
                            .primary()
                            .label(t!("files.apply").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                if apply(cx) {
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
    });
}

/// A line of small text under a control.
fn note(text: String, color: Hsla) -> Div {
    div().text_xs().text_color(color).child(text)
}

impl PermsEditor {
    /// Read, write and execute for owner, group and others.
    fn render_grid(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let cell = |w: f32| div().w(px(w)).flex_none();
        let mut grid = div().v_flex().gap_1().child(
            div()
                .h_flex()
                .text_xs()
                .text_color(muted)
                .child(cell(90.))
                .children(
                    WHAT.iter()
                        .map(|(k, _)| cell(70.).child(t!(*k).to_string())),
                ),
        );
        for (who, shift) in WHO {
            let mut row = div()
                .h_flex()
                .text_sm()
                .child(cell(90.).child(t!(who).to_string()));
            for (what, b) in WHAT {
                let bit = b << shift;
                let label = format!("{} {}", t!(who), t!(what));
                row = row.child(cell(70.).child(self.checkbox(
                    ("perm-bit", bit as usize),
                    bit,
                    label,
                    cx,
                )));
            }
            grid = grid.child(row);
        }
        grid
    }

    /// The setuid, setgid and sticky checkboxes.
    fn render_special(&self, cx: &mut Context<Self>) -> Div {
        div().h_flex().gap_4().text_sm().children(
            [
                (SETUID, "files.perms.setuid"),
                (SETGID, "files.perms.setgid"),
                (STICKY, "files.perms.sticky"),
            ]
            .map(|(bit, key)| {
                self.checkbox(("perm-special", bit as usize), bit, t!(key).to_string(), cx)
                    .label(t!(key).to_string())
            }),
        )
    }

    /// The octal field with the symbolic form (rwxr-xr-x) next to it.
    fn render_octal_row(&self, cx: &App) -> Div {
        let symbolic = (!self.unknown).then(|| self.state.symbolic());
        div()
            .h_flex()
            .gap_3()
            .items_center()
            .child(div().text_sm().child(t!("files.perms.octal").to_string()))
            .child(
                div().w(px(120.)).child(
                    Input::new(&self.octal)
                        .aria_label(t!("files.perms.octal").to_string())
                        .font_family("Cascadia Mono"),
                ),
            )
            .children(symbolic.map(|symbolic| {
                div()
                    .font_family("Cascadia Mono")
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(symbolic)
            }))
    }

    /// Adds owner, group and the Refresh button to `body`. Without an
    /// account list a field for the number replaces the dropdown.
    fn owner_fields(&self, body: Div, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let (no_users, no_groups) = self.lists_empty();
        let owner_field = |label: String,
                           select: &ChoiceSelect<Option<u32>>,
                           num: &Entity<InputState>,
                           empty: bool,
                           id: &'static str| {
            div()
                .flex_1()
                .v_flex()
                .gap_1()
                .child(div().text_xs().text_color(muted).child(label.clone()))
                .child(if empty {
                    Input::new(num).aria_label(label).into_any_element()
                } else {
                    Select::new(select)
                        .id(id)
                        .accessibility_label(label)
                        .into_any_element()
                })
        };
        let hint = if no_users && no_groups && !self.loading_accounts {
            t!("files.perms.no_accounts")
        } else {
            t!("files.perms.owner_hint")
        };
        body.child(
            div()
                .h_flex()
                .gap_2()
                .items_end()
                .child(owner_field(
                    t!("files.perms.owner_label").to_string(),
                    &self.owner,
                    &self.owner_num,
                    no_users,
                    "perm-owner",
                ))
                .child(owner_field(
                    t!("files.perms.group_label").to_string(),
                    &self.group,
                    &self.group_num,
                    no_groups,
                    "perm-group",
                ))
                .child(
                    Button::new("perm-accounts-refresh")
                        .ghost()
                        .small()
                        .icon(IconName::RefreshCw)
                        .loading(self.loading_accounts)
                        .tooltip(t!("files.perms.refresh_accounts").to_string())
                        .accessibility_label(t!("files.perms.refresh_accounts").to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.loading_accounts = true;
                            cx.notify();
                            (this.on_refresh)(window, cx);
                        })),
                ),
        )
        .child(note(hint.to_string(), muted))
    }

    /// Adds "apply to the folder's content" and its options to `body`.
    fn recurse_options(&self, body: Div, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let on = self.recursive;
        let r = self.recurse;
        body.child(
            Checkbox::new("perm-recursive")
                .label(t!("files.perms.recursive").to_string())
                .checked(on)
                .on_click(cx.listener(|this, on: &bool, _, cx| {
                    this.recursive = *on;
                    cx.notify();
                })),
        )
        .when(on, |d| {
            d.child(note(t!("files.perms.race_note").to_string(), muted).pl_6())
        })
        .child(
            div()
                .pl_6()
                .v_flex()
                .gap_1()
                .text_sm()
                .child(
                    Checkbox::new("perm-rec-dirs")
                        .label(t!("files.perms.rec_dirs").to_string())
                        .checked(r.dirs)
                        .disabled(!on)
                        .on_click(cx.listener(|this, v: &bool, _, cx| {
                            this.recurse.dirs = *v;
                            cx.notify();
                        })),
                )
                .child(
                    Checkbox::new("perm-rec-files")
                        .label(t!("files.perms.rec_files").to_string())
                        .checked(r.files)
                        .disabled(!on)
                        .on_click(cx.listener(|this, v: &bool, _, cx| {
                            this.recurse.files = *v;
                            cx.notify();
                        })),
                )
                .child(
                    Checkbox::new("perm-rec-x")
                        .label(t!("files.perms.rec_x").to_string())
                        .checked(r.x_dirs_only)
                        .disabled(!on || !r.files)
                        .on_click(cx.listener(|this, v: &bool, _, cx| {
                            this.recurse.x_dirs_only = *v;
                            cx.notify();
                        })),
                ),
        )
    }
}

impl Render for PermsEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        div()
            .v_flex()
            .gap_3()
            .child(self.render_octal_row(cx))
            .when(self.unknown, |d| {
                d.child(note(t!("files.perms.unknown_note").to_string(), muted))
            })
            .when(self.octal_bad, |d| {
                d.child(note(t!("files.perms.octal_hint").to_string(), danger))
            })
            .child(self.render_grid(cx))
            .child(self.render_special(cx))
            .when(self.target.can_owner, |d| self.owner_fields(d, cx))
            .when(self.target.can_recurse, |d| self.recurse_options(d, cx))
            .when(self.target.has_link, |d| {
                d.child(note(t!("files.perms.links_skipped").to_string(), muted))
            })
            .children(self.error.clone().map(|e| note(e, danger)))
    }
}
