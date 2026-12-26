//! Lowering module: stmt (P1.4 parser split).

mod assign;
mod assign_array;
mod binding;
mod control;
mod partial_moves;

use std::collections::HashMap;

use super::context::TypeDisplay;
use super::route_body_stmt::*;
use super::{Kind, Parser, Printed, Statement, Type};

mod scalar;
