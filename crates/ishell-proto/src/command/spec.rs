// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The contract of every command: the one table behind `command/list`, `:help` and
//! Tab. Descriptions are in Portuguese, like everything the interface shows.

use std::sync::LazyLock;

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};

use super::call::{
    AddToArgs, BranchArgs, CheckoutArgs, ExportArgs, LyricsOffsetArgs, MoveArgs, NameArgs, NoArgs,
    NumberArgs, PathArgs, PlayArgs, PlayTracksArgs, QueueAddArgs, QueueItemArgs, RelinkArgs,
    SeekArgs, SetArgs, VolumeArgs, WriteArgs,
};
use super::parser::{StatsPeriod, StatsTop};

/// What a command may touch. The names are the ones ae uses, where it has the same
/// effect.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Effect {
    Pure,
    Playback,
    ReadFile,
    WriteQueue,
    WriteLibrary,
    WriteFile,
    Network,
}

impl Effect {
    pub const ALL: [Self; 7] = [
        Self::Pure,
        Self::Playback,
        Self::ReadFile,
        Self::WriteQueue,
        Self::WriteLibrary,
        Self::WriteFile,
        Self::Network,
    ];
}

/// Who runs a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runs {
    Daemon,
    /// Each interface has its own, and the daemon refuses it.
    Interface,
    /// The daemon, once the interface has said which item is selected.
    Selection,
}

/// When a command is refused without `confirm: true`. Whatever discards data that
/// was not saved (an edited queue, changes to the playlist, the config) or deletes
/// saved data asks for it, with no exception: the daemon also serves scripts and AIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Confirm {
    Never,
    Always,
    /// Only with `force: true`. Without it, the command itself refuses to discard
    /// anything (`E37`).
    WithForce,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandSpec {
    /// What is typed, without the `:`. It may have two words (`library add`).
    pub name: String,
    /// Other ways to type the name.
    pub aliases: Vec<String>,
    /// A whole line, without the `:`, for `:help`.
    pub example: String,
    pub description: String,
    /// The strongest effect it may have. See [`super::call::Call::effect`].
    pub effect: Effect,
    pub runs: Runs,
    pub confirm: Confirm,
    /// `false` for what exists on Android and does nothing here.
    pub available: bool,
    /// JSON Schema of `args`.
    pub args: Schema,
}

impl CommandSpec {
    fn new<Args: JsonSchema>(
        runs: Runs,
        name: &str,
        aliases: &[&str],
        effect: Effect,
        example: &str,
        description: &str,
    ) -> Self {
        // Every schema would repeat the same `$schema`.
        let settings = SchemaSettings::draft2020_12().with(|settings| settings.meta_schema = None);
        Self {
            name: name.to_owned(),
            aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
            example: example.to_owned(),
            description: description.to_owned(),
            effect,
            runs,
            confirm: Confirm::Never,
            available: true,
            args: settings.into_generator().into_root_schema_for::<Args>(),
        }
    }

    fn confirm(mut self, confirm: Confirm) -> Self {
        self.confirm = confirm;
        self
    }

    fn not_on_desktop(mut self) -> Self {
        self.available = false;
        self
    }
}

/// The arguments of `:stats`, which only the interface uses.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
#[allow(dead_code, reason = "only its schema is used")]
struct StatsArgs {
    period: Option<StatsPeriod>,
    top: Option<StatsTop>,
}

/// The arguments of `:theme` and `:viz`.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
#[allow(dead_code, reason = "only its schema is used")]
struct PickerArgs {
    /// Without it, the picker opens.
    value: Option<String>,
}

/// Every command, in the order of `:help`.
pub fn commands() -> &'static [CommandSpec] {
    &COMMANDS
}

/// The command with this name or alias.
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS
        .iter()
        .find(|spec| spec.name == name || spec.aliases.iter().any(|a| a == name))
}

static COMMANDS: LazyLock<Vec<CommandSpec>> = LazyLock::new(table);

#[rustfmt::skip]
fn table() -> Vec<CommandSpec> {
    use Effect::{Playback, Pure, ReadFile, WriteFile, WriteLibrary, WriteQueue};
    use Runs::{Daemon, Interface, Selection};
    type Spec = CommandSpec;

    vec![
        // Modes. The numbers are aliases.
        Spec::new::<NoArgs>(Interface, "home", &["1"], Pure, "home", "abre a home"),
        Spec::new::<NoArgs>(Interface, "player", &["2"], Pure, "player", "abre o player"),
        Spec::new::<NoArgs>(Interface, "playlist", &["list", "3"], Pure, "playlist", "abre a playlist"),
        Spec::new::<NoArgs>(Interface, "library", &["lib", "4"], Pure, "library", "abre a biblioteca"),
        Spec::new::<NoArgs>(Interface, "lyrics", &["lyr", "6"], Pure, "lyrics", "abre a letra"),
        Spec::new::<NoArgs>(Interface, "monitor", &["mon", "7"], Pure, "monitor", "abre o monitor"),
        Spec::new::<StatsArgs>(Interface, "stats", &["stat", "8"], Pure, "stats month", "estatísticas do período: week, month, year ou all; top artists, albums ou tracks"),
        Spec::new::<NoArgs>(Interface, "config", &["cfg", "c"], Pure, "config", "abre a configuração"),
        Spec::new::<NoArgs>(Interface, "q", &[], Pure, "q", "volta para a home; na home, fecha a interface e a música segue"),

        // Playback.
        Spec::new::<PlayArgs>(Daemon, "play", &[], Playback, "play", "toca; com um item da fila selecionado, toca ele"),
        Spec::new::<NoArgs>(Daemon, "pause", &[], Playback, "pause", "pausa"),
        Spec::new::<NoArgs>(Daemon, "toggle", &[], Playback, "toggle", "toca ou pausa"),
        Spec::new::<NoArgs>(Daemon, "stop", &[], Playback, "stop", "para e volta ao começo da faixa"),
        Spec::new::<NoArgs>(Daemon, "next", &[], Playback, "next", "próxima faixa"),
        Spec::new::<NoArgs>(Daemon, "prev", &[], Playback, "prev", "faixa anterior"),
        Spec::new::<SeekArgs>(Daemon, "seek", &[], Playback, "seek 1:20", "vai para um ponto da faixa; +5s e -5s avançam e voltam"),
        Spec::new::<VolumeArgs>(Daemon, "vol", &[], Playback, "vol 70", "volume do ishell, de 0 a 100; +5 e -5 somam e tiram; o do sistema não muda"),
        Spec::new::<NoArgs>(Daemon, "repeat", &[], Playback, "repeat", "muda a repetição: desligada, tudo, uma faixa"),
        Spec::new::<NoArgs>(Daemon, "shuffle", &[], Playback, "shuffle", "liga ou desliga o embaralhar"),

        // Queue and playlists.
        Spec::new::<QueueAddArgs>(Selection, "queue add", &[], WriteQueue, "queue add", "põe a faixa selecionada na fila"),
        Spec::new::<NoArgs>(Daemon, "queue clear", &[], WriteQueue, "queue clear", "esvazia a fila").confirm(Confirm::Always),
        Spec::new::<QueueItemArgs>(Selection, "rm", &[], WriteQueue, "rm", "tira o item selecionado da fila"),
        Spec::new::<MoveArgs>(Selection, "mv", &[], WriteQueue, "mv up", "move o item selecionado: up ou down"),
        Spec::new::<AddToArgs>(Selection, "add-to", &[], WriteLibrary, "add-to foco", "adiciona a faixa selecionada a uma playlist, ou à fila com queue"),
        Spec::new::<WriteArgs>(Daemon, "w", &["commit"], WriteLibrary, "w noite calma", "commita a playlist; a mensagem é opcional"),
        Spec::new::<BranchArgs>(Daemon, "branch", &[], WriteLibrary, "branch foco", "salva a fila numa playlist nova"),
        Spec::new::<CheckoutArgs>(Daemon, "co", &["checkout"], WriteQueue, "co foco", "muda de playlist ou de commit; com ! descarta o que não foi salvo").confirm(Confirm::WithForce),
        Spec::new::<NoArgs>(Daemon, "log", &[], Pure, "log", "mostra os commits da playlist"),
        Spec::new::<NameArgs>(Daemon, "diff", &[], Pure, "diff foco", "compara com outra playlist"),
        Spec::new::<NameArgs>(Daemon, "rename", &[], WriteLibrary, "rename foco", "renomeia a playlist atual"),
        Spec::new::<NameArgs>(Daemon, "dup", &[], WriteLibrary, "dup foco-2", "duplica a playlist atual"),
        Spec::new::<NameArgs>(Daemon, "delete", &[], WriteLibrary, "delete! foco", "apaga uma playlist").confirm(Confirm::Always),

        // Library.
        Spec::new::<NoArgs>(Daemon, "scan", &["rescan"], ReadFile, "scan", "procura músicas agora"),
        Spec::new::<PathArgs>(Daemon, "library add", &["lib add", "add-folder"], WriteLibrary, "library add ~/music", "adiciona uma pasta à biblioteca"),
        Spec::new::<NoArgs>(Daemon, "library ls", &["lib ls", "sources"], Pure, "library ls", "lista as pastas da biblioteca"),
        Spec::new::<NumberArgs>(Daemon, "library rm", &["lib rm"], WriteLibrary, "library rm 2", "tira uma pasta da biblioteca; os arquivos continuam lá"),
        Spec::new::<PlayTracksArgs>(Selection, "library play", &["lib play"], WriteQueue, "library play", "põe na fila o que está selecionado na biblioteca, no lugar do que havia, e toca; com ! descarta o que não foi salvo").confirm(Confirm::WithForce),
        Spec::new::<RelinkArgs>(Selection, "relink", &[], WriteLibrary, "relink", "religa uma faixa que sumiu ao arquivo que ela é agora"),
        Spec::new::<NoArgs>(Daemon, "messages", &[], Pure, "messages", "arquivos que não puderam ser lidos"),
        Spec::new::<LyricsOffsetArgs>(Daemon, "lyrics offset", &["lyr offset"], WriteFile, "lyrics offset +100", "adianta a letra, em ms; sem sinal, define o valor"),
        Spec::new::<NoArgs>(Daemon, "history clear", &[], WriteLibrary, "history clear", "apaga o histórico").confirm(Confirm::Always),

        // Config.
        Spec::new::<SetArgs>(Daemon, "set", &[], WriteFile, "set chave=valor", "muda uma configuração; :set chave? mostra"),
        Spec::new::<NoArgs>(Daemon, "set all&", &[], WriteFile, "set all&", "restaura todos os padrões").confirm(Confirm::Always),
        Spec::new::<NoArgs>(Daemon, "undo", &["u"], WriteFile, "undo", "desfaz a última mudança da configuração"),
        Spec::new::<PickerArgs>(Interface, "theme", &[], WriteFile, "theme gruvbox", "escolhe o tema; com nome, o mesmo que :set theme=nome"),
        Spec::new::<PickerArgs>(Interface, "viz", &[], WriteFile, "viz bars", "escolhe o visualizador; com nome, o mesmo que :set viz=nome"),
        Spec::new::<NoArgs>(Interface, "viz full", &[], Pure, "viz full", "visualizador em tela cheia, em qualquer modo"),
        Spec::new::<NoArgs>(Interface, "wallpaper pick", &[], WriteFile, "wallpaper pick", "escolhe a imagem do fundo; ainda não existe no desktop").not_on_desktop(),
        Spec::new::<ExportArgs>(Daemon, "export", &[], WriteFile, "export", "salva playlists, histórico e config num arquivo com a data, na home ou onde for dito, sem senha"),
        Spec::new::<PathArgs>(Daemon, "import", &[], WriteFile, "import! ~/ishell.zip", "troca playlists, histórico e config pelos do arquivo").confirm(Confirm::Always),

        // The rest.
        // Stopping a scan is as strong as starting one.
        Spec::new::<NumberArgs>(Daemon, "kill", &[], ReadFile, "kill 3", "para um job do monitor"),
        Spec::new::<NoArgs>(Interface, "help", &[], Pure, "help", "lista os comandos"),
        Spec::new::<NoArgs>(Interface, "about", &[], Pure, "about", "versão e licença"),
        Spec::new::<NoArgs>(Interface, "lock", &[], Pure, "lock", "não se aplica no desktop").not_on_desktop(),
        Spec::new::<NoArgs>(Interface, "unlock", &[], Pure, "unlock", "não se aplica no desktop").not_on_desktop(),
        Spec::new::<NoArgs>(Daemon, "shutdown", &[], Playback, "shutdown", "encerra o ishelld; a música para"),
    ]
}
