// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A command ready for the daemon to run: every argument explicit, including the
//! item that was selected on the screen.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::parser::Direction;
use super::spec::{self, CommandSpec, Confirm, Effect, Runs};
use crate::error::IshellError;
use crate::jsonrpc::{ErrorCode, ErrorObject};

/// What `:lock` and the others that only exist on Android answer.
const NOT_ON_DESKTOP: &str = "não se aplica no desktop";

/// `{"name": …, "args": {…}}`, where the name is the one in the table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "name", content = "args")]
pub enum Call {
    #[serde(rename = "play")]
    Play(PlayArgs),
    #[serde(rename = "pause")]
    Pause(NoArgs),
    #[serde(rename = "toggle")]
    Toggle(NoArgs),
    #[serde(rename = "stop")]
    Stop(NoArgs),
    #[serde(rename = "next")]
    Next(NoArgs),
    #[serde(rename = "prev")]
    Previous(NoArgs),
    #[serde(rename = "seek")]
    Seek(SeekArgs),
    #[serde(rename = "vol")]
    SetVolume(VolumeArgs),
    #[serde(rename = "repeat")]
    CycleRepeat(NoArgs),
    #[serde(rename = "shuffle")]
    ToggleShuffle(NoArgs),
    #[serde(rename = "queue add")]
    QueueAdd(QueueAddArgs),
    #[serde(rename = "queue clear")]
    ClearQueue(NoArgs),
    #[serde(rename = "rm")]
    Remove(QueueItemArgs),
    #[serde(rename = "mv")]
    Move(MoveArgs),
    #[serde(rename = "add-to")]
    AddTo(AddToArgs),
    #[serde(rename = "w")]
    Write(WriteArgs),
    #[serde(rename = "branch")]
    CreateBranch(BranchArgs),
    #[serde(rename = "co")]
    Checkout(CheckoutArgs),
    #[serde(rename = "log")]
    Log(NoArgs),
    #[serde(rename = "diff")]
    Diff(NameArgs),
    #[serde(rename = "rename")]
    Rename(NameArgs),
    #[serde(rename = "dup")]
    Duplicate(NameArgs),
    #[serde(rename = "delete")]
    Delete(NameArgs),
    #[serde(rename = "scan")]
    Scan(NoArgs),
    #[serde(rename = "library add")]
    AddRoot(PathArgs),
    #[serde(rename = "library ls")]
    ListRoots(NoArgs),
    #[serde(rename = "library rm")]
    RemoveRoot(NumberArgs),
    #[serde(rename = "library play")]
    PlayTracks(PlayTracksArgs),
    #[serde(rename = "relink")]
    Relink(RelinkArgs),
    #[serde(rename = "messages")]
    Messages(NoArgs),
    #[serde(rename = "lyrics offset")]
    LyricsOffset(LyricsOffsetArgs),
    #[serde(rename = "history clear")]
    ClearHistory(NoArgs),
    #[serde(rename = "set")]
    Set(SetArgs),
    #[serde(rename = "set all&")]
    ResetConfig(NoArgs),
    #[serde(rename = "undo")]
    Undo(NoArgs),
    #[serde(rename = "export")]
    Export(ExportArgs),
    #[serde(rename = "import")]
    Import(PathArgs),
    #[serde(rename = "kill")]
    Kill(NumberArgs),
    #[serde(rename = "shutdown")]
    Shutdown(NoArgs),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoArgs {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayArgs {
    /// The queue item to jump to. Without it, playback resumes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<QueueItemArgs>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueueItemArgs {
    pub item_id: String,
    /// The revision of the queue in which the item was seen.
    pub rev: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveArgs {
    pub item_id: String,
    /// The revision of the queue in which the item was seen.
    pub rev: u64,
    pub direction: Direction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeekArgs {
    /// Negative only when relative.
    pub position_ms: i64,
    /// Added to the current position instead of replacing it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relative: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VolumeArgs {
    /// Negative only when relative.
    #[schemars(range(min = -100, max = 100))]
    pub percent: i16,
    /// Added to the current volume instead of replacing it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relative: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueueAddArgs {
    /// Library tracks, in the order they go to the end of the queue.
    #[schemars(length(min = 1))]
    pub recording_ids: Vec<String>,
    /// When given, the command is refused if the queue has changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayTracksArgs {
    /// Library tracks, which take the place of the queue.
    #[schemars(length(min = 1))]
    pub recording_ids: Vec<String>,
    /// Which of them plays first, from 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start: u32,
    /// Discards what was not saved (`:library play!`). Needs `confirm: true`.
    #[serde(default)]
    pub force: bool,
}

// Serde passes a reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(number: &u32) -> bool {
    *number == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddToArgs {
    /// `queue` or the name of a playlist.
    #[schemars(length(min = 1))]
    pub target: String,
    #[schemars(length(min = 1))]
    pub recording_ids: Vec<String>,
    /// When given, the command is refused if the queue has changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteArgs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NameArgs {
    #[schemars(length(min = 1))]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BranchArgs {
    #[schemars(length(min = 1))]
    pub name: String,
    /// Creates it with no tracks. The queue is not touched, and the playlist is not
    /// checked out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub empty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelinkArgs {
    /// The missing track, from `library/missing`.
    #[schemars(length(min = 1))]
    pub identity_id: String,
    /// The track of the library that it is now. Any will do, not only a candidate.
    #[schemars(length(min = 1))]
    pub recording_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckoutArgs {
    /// The name of a playlist or the hash of a commit.
    #[schemars(length(min = 1))]
    pub target: String,
    /// Discards what was not saved (`:co!`). Needs `confirm: true`.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PathArgs {
    /// Absolute, or starting with `~/`: the daemon has another working directory.
    #[schemars(length(min = 1))]
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportArgs {
    /// A file that doesn't exist yet or a folder: absolute, or starting with `~/`. Without it, or
    /// with a folder, the name has the date. The default folder is the home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NumberArgs {
    /// The number in the list the command refers to.
    pub number: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LyricsOffsetArgs {
    pub ms: i64,
    /// Added to the current offset instead of replacing it.
    #[serde(default)]
    pub relative: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetArgs {
    #[schemars(length(min = 1))]
    pub key: String,
    /// Without it, the command only shows the current value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl Call {
    /// Reads a call from its two parts. `name` may be an alias; `args` may be
    /// missing when the command needs none.
    pub fn from_parts(name: &str, args: Option<&Value>) -> Result<Self, ErrorObject> {
        let spec = spec::find(name).ok_or_else(|| IshellError::UnknownCommand(name.to_owned()))?;
        if !spec.available {
            return Err(not_on_desktop());
        }
        if spec.runs == Runs::Interface {
            return Err(interface_command(name));
        }
        let args = args.cloned().unwrap_or_else(|| json!({}));
        // Serde would also take a struct written as an array.
        if !args.is_object() {
            let message = format!("{}: args must be an object", spec.name);
            return Err(ErrorObject::new(ErrorCode::INVALID_PARAMS, message));
        }
        let call: Self =
            serde_json::from_value(json!({"name": spec.name, "args": args})).map_err(|error| {
                ErrorObject::new(ErrorCode::INVALID_PARAMS, format!("{}: {error}", spec.name))
            })?;
        call.check(&args)?;
        Ok(call)
    }

    /// What the schema says and the types don't.
    fn check(&self, args: &Value) -> Result<(), IshellError> {
        match self {
            Self::SetVolume(VolumeArgs { percent, relative })
                if !(if *relative { -100 } else { 0 }..=100).contains(percent) =>
            {
                return Err(IshellError::InvalidArgument(format!("vol {percent}")));
            }
            Self::Seek(SeekArgs {
                position_ms: position_ms @ ..0,
                relative: false,
            }) => {
                return Err(IshellError::InvalidArgument(format!("seek {position_ms}")));
            }
            _ => {}
        }
        let empty = |value: &Value| match value {
            Value::String(text) => text.trim().is_empty(),
            Value::Array(items) => items.is_empty(),
            _ => false,
        };
        let required = [
            "name",
            "target",
            "path",
            "key",
            "recording_ids",
            "identity_id",
            "recording_id",
        ];
        if required
            .iter()
            .any(|field| args.get(field).is_some_and(empty))
        {
            return Err(IshellError::ArgumentRequired(self.spec().name.clone()));
        }
        Ok(())
    }

    /// The name in the table and the arguments, as `command/run` takes them.
    pub fn to_parts(&self) -> (String, Map<String, Value>) {
        match serde_json::to_value(self) {
            Ok(Value::Object(mut fields)) => match (fields.remove("name"), fields.remove("args")) {
                (Some(Value::String(name)), Some(Value::Object(args))) => (name, args),
                _ => unreachable!("Call is tagged by name and every args is a struct"),
            },
            _ => unreachable!("Call is an object with string keys"),
        }
    }

    pub fn spec(&self) -> &'static CommandSpec {
        spec::find(&self.to_parts().0).expect("every call is in the table")
    }

    /// The effect of this call, which may be milder than the one in the table.
    pub fn effect(&self) -> Effect {
        match self {
            Self::Set(SetArgs { value: None, .. }) => Effect::Pure,
            Self::AddTo(AddToArgs { target, .. }) if target == "queue" => Effect::WriteQueue,
            _ => self.spec().effect,
        }
    }

    /// Whether this call is refused without `confirm: true`.
    pub fn needs_confirmation(&self) -> bool {
        match self.spec().confirm {
            Confirm::Never => false,
            Confirm::Always => true,
            Confirm::WithForce => matches!(
                self,
                Self::Checkout(CheckoutArgs { force: true, .. })
                    | Self::PlayTracks(PlayTracksArgs { force: true, .. })
            ),
        }
    }

    /// Refuses a destructive call that was not confirmed.
    pub fn require_confirmation(&self, confirm: bool) -> Result<(), ErrorObject> {
        if confirm || !self.needs_confirmation() {
            return Ok(());
        }
        Err(ErrorObject::new(
            ErrorCode::CONFIRMATION_REQUIRED,
            self.confirmation(),
        ))
    }

    /// What to show before a destructive command, with the texts of Android.
    fn confirmation(&self) -> String {
        match self {
            Self::Delete(NameArgs { name }) => format!("use :delete! {name} para confirmar"),
            Self::ClearQueue(_) => "confirme para esvaziar a fila".to_owned(),
            Self::Checkout(_) | Self::PlayTracks(_) => {
                "confirme para descartar o que não foi salvo".to_owned()
            }
            Self::Import(_) => "use :import! para confirmar · troca tudo pelo arquivo".to_owned(),
            Self::ClearHistory(_) => "confirme para apagar o histórico".to_owned(),
            Self::ResetConfig(_) => "confirme para restaurar os padrões".to_owned(),
            _ => "confirme para continuar".to_owned(),
        }
    }
}

pub(super) fn not_on_desktop() -> ErrorObject {
    ErrorObject::new(ErrorCode::NOT_ON_DESKTOP, NOT_ON_DESKTOP)
}

pub(super) fn interface_command(typed: &str) -> ErrorObject {
    ErrorObject::new(
        ErrorCode::INTERFACE_COMMAND,
        format!("{typed}: comando da interface"),
    )
}
