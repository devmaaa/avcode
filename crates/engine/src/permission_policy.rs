//! The decision for a single permission request, independent of the harness.

use avcode_events::{PermissionMode, ToolKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Ask,
    AllowOnce,
    Refuse,
}

pub(crate) fn decide(
    mode: PermissionMode,
    kind: ToolKind,
    inside: bool,
    engine_decides: bool,
) -> Decision {
    let read = matches!(kind, ToolKind::Read | ToolKind::Search);
    let file_change = matches!(kind, ToolKind::Edit | ToolKind::Move | ToolKind::Delete);
    match mode {
        PermissionMode::Unknown | PermissionMode::ReadOnly if !read => Decision::Refuse,
        PermissionMode::AutoReview | PermissionMode::FullAccess
            if engine_decides && kind == ToolKind::Delegate =>
        {
            Decision::AllowOnce
        }
        PermissionMode::AcceptEdits if engine_decides && inside && file_change => {
            Decision::AllowOnce
        }
        _ => Decision::Ask,
    }
}

#[cfg(test)]
mod tests {
    use super::Decision::{AllowOnce, Ask, Refuse};
    use super::*;

    #[test]
    fn every_kind_in_every_mode_inside_and_outside_the_folder() {
        let kinds = [
            ToolKind::Read,
            ToolKind::Search,
            ToolKind::Edit,
            ToolKind::Move,
            ToolKind::Delete,
            ToolKind::Execute,
            ToolKind::Think,
            ToolKind::Fetch,
            ToolKind::SwitchMode,
            ToolKind::Other,
        ];
        let read_only = [
            Ask, Ask, Refuse, Refuse, Refuse, Refuse, Refuse, Refuse, Refuse, Refuse,
        ];
        let ask = [Ask; 10];
        let edits = [
            Ask, Ask, AllowOnce, AllowOnce, AllowOnce, Ask, Ask, Ask, Ask, Ask,
        ];
        for (mode, with_engine, otherwise) in [
            (PermissionMode::Unknown, read_only, read_only),
            (PermissionMode::ReadOnly, read_only, read_only),
            (PermissionMode::Ask, ask, ask),
            (PermissionMode::AcceptEdits, edits, ask),
            (PermissionMode::AutoReview, ask, ask),
            (PermissionMode::FullAccess, ask, ask),
        ] {
            for (index, kind) in kinds.into_iter().enumerate() {
                for (inside, flag) in [(true, true), (true, false), (false, true), (false, false)] {
                    let expected = if inside && flag {
                        with_engine
                    } else {
                        otherwise
                    };
                    assert_eq!(
                        decide(mode, kind, inside, flag),
                        expected[index],
                        "{mode:?} {kind:?} inside={inside} engine_decides={flag}"
                    );
                }
            }
        }
    }
}
