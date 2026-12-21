// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `:` commands.

//!
//! A line goes through [`parser`], which knows only the text, and [`route`], which
//! says who runs it. What the daemon runs is a [`call::Call`], with nothing left to
//! guess. [`spec`] has the contract of every command.

pub mod call;
pub mod parser;
pub mod route;
pub mod spec;
