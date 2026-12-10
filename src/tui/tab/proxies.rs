mod content;
mod handlers;
mod render;
mod tree;

use super::dev::*;
pub(in crate::tui) use content::Proxies;

pub(in crate::tui) fn default_bindings() -> DefaultBindings<Action> {
    DefaultBindings::new()
        .with_keys([
            (KeyCode::Up, Action::MoveUp),
            (KeyCode::Down, Action::MoveDown),
            (KeyCode::Char('k'), Action::MoveUp),
            (KeyCode::Char('j'), Action::MoveDown),
            (KeyCode::Char('h'), Action::Parent),
            (KeyCode::Char('l'), Action::Expand),
            (KeyCode::Enter, Action::Select),
            (KeyCode::Char('/'), Action::Search),
            (KeyCode::Char('t'), Action::TestDelay),
            (KeyCode::Char('r'), Action::Refresh),
            (KeyCode::Char('f'), Action::GroupSelect),
            (KeyCode::Char('F'), Action::FzfFind),
            (KeyCode::Char('G'), Action::GoBottom),
        ])
        .with_chords(KeyCode::Char('g'), [(KeyCode::Char('g'), Action::GoTop)])
        .with_chords(
            KeyCode::Char('s'),
            [
                (KeyCode::Char('n'), Action::SortByName),
                (KeyCode::Char('d'), Action::SortByDelay),
                (KeyCode::Char('r'), Action::ResetSort),
            ],
        )
        .with_chords(
            KeyCode::Char('S'),
            [
                (KeyCode::Char('n'), Action::GlobalSortByName),
                (KeyCode::Char('d'), Action::GlobalSortByDelay),
                (KeyCode::Char('r'), Action::GlobalResetSort),
            ],
        )
        .with_chords(
            KeyCode::Char('a'),
            [
                (KeyCode::Char('f'), Action::CollapseAll),
                (KeyCode::Char('e'), Action::ExpandAll),
                (KeyCode::Char('t'), Action::TestAllDelay),
            ],
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(in crate::tui) enum Action {
    MoveUp,
    MoveDown,
    Parent,
    Expand,
    Select,
    GoTop,
    GoBottom,
    CollapseAll,
    ExpandAll,
    TestDelay,
    TestAllDelay,
    Refresh,
    Search,
    FzfFind,
    GroupSelect,
    ResetSort,
    SortByName,
    SortByDelay,
    GlobalResetSort,
    GlobalSortByName,
    GlobalSortByDelay,
}

impl Document for Action {
    fn get_doc(&self) -> &'static str {
        use crate::tui::key::consts::*;
        match self {
            Self::MoveUp => MOVE_UP,
            Self::MoveDown => MOVE_DOWN,
            Self::Parent => "Go to parent",
            Self::Expand => "Expand/Jump to group",
            Self::Select => "Select",
            Self::GoTop => GO_TOP,
            Self::GoBottom => GO_BOTTOM,
            Self::CollapseAll => "Collapse all",
            Self::ExpandAll => "Expand all",
            Self::TestDelay => "Test delay",
            Self::TestAllDelay => "Test all delay",
            Self::Refresh => "Refresh",
            Self::Search => FILTER,
            Self::FzfFind => "Find proxy",
            Self::GroupSelect => "Group select",
            Self::SortByDelay => "Sort by delay",
            Self::SortByName => "Sort by name",
            Self::ResetSort => "Reset sort",
            Self::GlobalSortByDelay => "Global sort by delay",
            Self::GlobalSortByName => "Global sort by name",
            Self::GlobalResetSort => "Global reset sort",
        }
    }
}
