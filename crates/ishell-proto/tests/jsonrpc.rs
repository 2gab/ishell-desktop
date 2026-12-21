// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use ishell_proto::error::IshellError;
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject, Id, Message, Notification, Request, Response};
use serde_json::{Value, json};

fn round_trip(message: Message) {
    let line = message.to_line();
    assert!(!line.contains('\n'), "{line}");
    assert_eq!(Message::from_line(&line), Ok(message), "{line}");
}

#[test]
fn every_kind_of_message_survives_a_round_trip() {
    round_trip(Message::Request(Request {
        id: Id::Number(7),
        method: "command/run".into(),
        params: Some(json!({"line": ":w duas\nlinhas"})),
    }));
    round_trip(Message::Request(Request {
        id: Id::String("a".into()),
        method: "command/list".into(),
        params: None,
    }));
    round_trip(Message::Notification(Notification {
        method: "event/player".into(),
        params: Some(json!({"rev": 42})),
    }));
    for outcome in [
        Ok(json!({"echo": null})),
        Ok(Value::Null),
        Err(ErrorObject::new(ErrorCode::INVALID_PARAMS, "x")),
        Err(ErrorObject::new(ErrorCode::STALE_REVISION, "x").with_data(json!({"rev": 3}))),
    ] {
        round_trip(Message::Response(Response {
            id: Some(Id::Number(7)),
            outcome: outcome.clone(),
        }));
        round_trip(Message::Response(Response { id: None, outcome }));
    }
}

#[test]
fn a_line_reads_well_by_hand() {
    let request = Request {
        id: Id::Number(7),
        method: "command/run".into(),
        params: Some(json!({})),
    };
    assert_eq!(
        Message::Request(request).to_line(),
        r#"{"jsonrpc":"2.0","id":7,"method":"command/run","params":{}}"#
    );
}

#[test]
fn bad_lines_are_rejected_with_the_id_they_had() {
    let cases = [
        ("{", ErrorCode::PARSE_ERROR, None),
        ("", ErrorCode::PARSE_ERROR, None),
        ("[]", ErrorCode::INVALID_REQUEST, None),
        (
            r#"{"id":1,"method":"x"}"#,
            ErrorCode::INVALID_REQUEST,
            Some(1),
        ),
        (
            r#"{"jsonrpc":"1.0","id":1,"method":"x"}"#,
            ErrorCode::INVALID_REQUEST,
            Some(1),
        ),
        (
            r#"{"jsonrpc":"2.0","id":1}"#,
            ErrorCode::INVALID_REQUEST,
            Some(1),
        ),
        (
            r#"{"jsonrpc":"2.0","id":1,"method":2}"#,
            ErrorCode::INVALID_REQUEST,
            Some(1),
        ),
        (
            r#"{"jsonrpc":"2.0","id":null,"method":"x"}"#,
            ErrorCode::INVALID_REQUEST,
            None,
        ),
        (
            r#"{"jsonrpc":"2.0","id":1.5,"method":"x"}"#,
            ErrorCode::INVALID_REQUEST,
            None,
        ),
        (
            r#"{"jsonrpc":"2.0","result":1}"#,
            ErrorCode::INVALID_REQUEST,
            None,
        ),
        (
            r#"{"jsonrpc":"2.0","id":1,"result":1,"error":{"code":1,"message":""}}"#,
            ErrorCode::INVALID_REQUEST,
            Some(1),
        ),
    ];
    for (line, code, id) in cases {
        let rejected = Message::from_line(line).expect_err(line);
        assert_eq!(rejected.error.code, code, "{line}");
        assert_eq!(rejected.id, id.map(Id::Number), "{line}");
        round_trip(Message::Response(rejected.into()));
    }
}

/// The texts of ishell-android: `PlaylistErrors.kt`, `CommandRouter.kt` and
/// `ConfigCommands.kt`.
#[test]
fn ishell_errors_have_the_android_texts_and_the_vim_number_as_code() {
    let cases = [
        (
            IshellError::NothingToWriteTo,
            32,
            "E32: sem playlist ativa — use :branch <nome>",
        ),
        (
            IshellError::UnsavedChanges,
            37,
            "E37: No write since last change (add ! to override)",
        ),
        (
            IshellError::UnsavedQueue,
            37,
            "E37: fila não salva · :branch <nome> ou !",
        ),
        (
            IshellError::ArgumentRequired("stats top".into()),
            471,
            "E471: Argument required: stats top",
        ),
        (
            IshellError::InvalidArgument("font=99".into()),
            474,
            "E474: Invalid argument: font=99",
        ),
        (
            IshellError::UnknownCommand("frobnicate".into()),
            492,
            "E492: Not an editor command: frobnicate",
        ),
        (
            IshellError::UnknownOption("colour".into()),
            518,
            "E518: Unknown option: colour",
        ),
        (IshellError::NoPlaylist, 1, "sem playlist ativa"),
        (IshellError::NothingToCommit, 1, "nada para commitar"),
        (IshellError::UnknownPlaylist, 1, "playlist desconhecida"),
        (IshellError::UnknownCommit, 1, "commit desconhecido"),
        (IshellError::UnknownItem, 1, "item desconhecido"),
        (IshellError::UnknownTrack, 1, "faixa desconhecida"),
        (
            IshellError::DuplicatePlaylist,
            1,
            "já existe uma playlist com esse nome",
        ),
        (
            IshellError::PlaylistCheckedOut,
            1,
            "playlist com checkout feito — use a fila",
        ),
        (IshellError::InvalidRange, 1, "intervalo inválido"),
        (
            IshellError::Database("locked".into()),
            1,
            "erro de banco de dados: locked",
        ),
    ];
    for (error, code, text) in cases {
        assert_eq!(
            ErrorObject::from(error),
            ErrorObject::new(ErrorCode(code), text)
        );
    }
}
