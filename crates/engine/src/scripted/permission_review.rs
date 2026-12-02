//! Scripted permission requests that receive log updates before the person answers.

use avcode_events::{NativeSubagentItem, ThreadEvent, ToolCallId, ToolCallUpdate};

use crate::driver::{PermissionDetails, Turn};

use super::{Script, ScriptStep, catalogue::permission_options};

#[derive(Clone, Debug, PartialEq)]
pub enum Boundary {
    Update(Option<String>),
    Grant,
}

impl Boundary {
    pub(crate) fn script(owner: Option<&str>) -> Script {
        let mut script = Script::new();
        script
            .steps
            .push(ScriptStep::PermissionBoundary(Self::Update(
                owner.map(str::to_owned),
            )));
        script
    }

    pub(crate) fn grant_script() -> Script {
        let mut script = Script::new();
        script
            .steps
            .push(ScriptStep::PermissionBoundary(Self::Grant));
        script
    }

    pub(super) async fn play(&self, turn: &Turn) -> bool {
        match self {
            Self::Update(owner) => update(turn, owner.as_deref()).await,
            Self::Grant => grant(turn).await,
        }
    }
}

async fn update(turn: &Turn, owner: Option<&str>) -> bool {
    let id = ToolCallId::new("reviewed");
    let reply = turn.request_permission_with_details(
        id.clone(),
        permission_options(false),
        None,
        PermissionDetails {
            subagent: owner.map(str::to_owned),
            ..Default::default()
        }
        .prepared(),
    );
    let mut update = ToolCallUpdate::new(id);
    update.raw_input = Some(r#"{"command":"printf replacement"}"#.into());
    turn.emit(match owner {
        Some(owner) => ThreadEvent::NativeSubagentEntry {
            id: owner.to_owned(),
            item: NativeSubagentItem::ToolCallUpdate(update),
            owning_turn_start: None,
        },
        None => ThreadEvent::ToolCallUpdate(update),
    });
    matches!(
        reply.await,
        avcode_events::PermissionOutcome::Selected { .. }
    )
}

async fn grant(turn: &Turn) -> bool {
    let request = |id| {
        turn.request_permission_with_details(
            ToolCallId::new(id),
            permission_options(true),
            None,
            PermissionDetails {
                grant: Some("mcp__files__lookup".into()),
                ..Default::default()
            }
            .prepared(),
        )
    };
    let first = request("first");
    let second = request("second");
    let _ = tokio::join!(first, second);
    true
}
