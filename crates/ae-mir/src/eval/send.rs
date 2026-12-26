//! Send snapshots of MIR values so spawned threads can rebuild them.

use ae_ty::{DefId, FloatTy, IntTy};

use super::{MapKey, MirValue, TokenCursor};
use crate::ir::AggregateKind;

#[derive(Clone, Debug)]
pub(crate) enum SendValue {
    Unit,
    Bool(bool),
    Char(char),
    Int(i128, IntTy),
    Float(f64, FloatTy),
    String(String),
    FnDef(DefId),
    Tuple(Vec<SendValue>),
    Array(Vec<SendValue>),
    Aggregate {
        kind: AggregateKind,
        fields: Vec<SendValue>,
    },
    Enum {
        def_id: usize,
        variant: usize,
        fields: Vec<SendValue>,
    },
    Vector(Vec<SendValue>),
    Slice(Vec<SendValue>),
    Map(Vec<(MapKey, SendValue)>),
    Tokens(TokenCursor),
    Dyn {
        vtid: usize,
        data: Box<SendValue>,
    },
    Ptr { elems: Vec<SendValue>, index: usize },
}

impl MirValue {
    pub(super) fn to_send(&self) -> SendValue {
        match self.peel() {
            MirValue::Unit => SendValue::Unit,
            MirValue::Bool(v) => SendValue::Bool(v),
            MirValue::Char(v) => SendValue::Char(v),
            MirValue::Int(v, ty) => SendValue::Int(v, ty),
            MirValue::Float(v, ty) => SendValue::Float(v, ty),
            MirValue::String(v) => SendValue::String(v),
            MirValue::FnDef(v) => SendValue::FnDef(v),
            MirValue::Tuple(fields) => SendValue::Tuple(fields.iter().map(MirValue::to_send).collect()),
            MirValue::Array(fields) => SendValue::Array(fields.iter().map(MirValue::to_send).collect()),
            MirValue::Aggregate { kind, fields } => SendValue::Aggregate {
                kind,
                fields: fields.iter().map(MirValue::to_send).collect(),
            },
            MirValue::Enum {
                def_id,
                variant,
                fields,
            } => SendValue::Enum {
                def_id,
                variant,
                fields: fields.iter().map(MirValue::to_send).collect(),
            },
            MirValue::Vector(elems) => {
                SendValue::Vector(elems.borrow().iter().map(MirValue::to_send).collect())
            }
            MirValue::Slice { buf, start, len } => SendValue::Slice(
                buf.borrow()
                    .get(start..start.saturating_add(len))
                    .unwrap_or(&[])
                    .iter()
                    .map(MirValue::to_send)
                    .collect(),
            ),
            MirValue::Map(entries) => SendValue::Map(
                entries
                    .borrow()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_send()))
                    .collect(),
            ),
            MirValue::Tokens(cursor) => SendValue::Tokens(cursor.borrow().clone()),
            MirValue::Dyn { vtid, data } => SendValue::Dyn {
                vtid,
                data: Box::new(data.to_send()),
            },
            MirValue::Ptr { buf, index } => SendValue::Ptr {
                elems: buf.borrow().iter().map(MirValue::to_send).collect(),
                index,
            },
            MirValue::Alias(_) | MirValue::Owner(_) => unreachable!("peel removes aliases"),
        }
    }

    pub(super) fn from_send(value: SendValue) -> Self {
        match value {
            SendValue::Unit => MirValue::Unit,
            SendValue::Bool(v) => MirValue::Bool(v),
            SendValue::Char(v) => MirValue::Char(v),
            SendValue::Int(v, ty) => MirValue::Int(v, ty),
            SendValue::Float(v, ty) => MirValue::Float(v, ty),
            SendValue::String(v) => MirValue::String(v),
            SendValue::FnDef(v) => MirValue::FnDef(v),
            SendValue::Tuple(fields) => {
                MirValue::Tuple(fields.into_iter().map(MirValue::from_send).collect())
            }
            SendValue::Array(fields) => {
                MirValue::Array(fields.into_iter().map(MirValue::from_send).collect())
            }
            SendValue::Aggregate { kind, fields } => MirValue::Aggregate {
                kind,
                fields: fields.into_iter().map(MirValue::from_send).collect(),
            },
            SendValue::Enum {
                def_id,
                variant,
                fields,
            } => MirValue::Enum {
                def_id,
                variant,
                fields: fields.into_iter().map(MirValue::from_send).collect(),
            },
            SendValue::Vector(elems) => {
                MirValue::vector(elems.into_iter().map(MirValue::from_send).collect())
            }
            SendValue::Slice(elems) => {
                let buf = std::rc::Rc::new(std::cell::RefCell::new(
                    elems.into_iter().map(MirValue::from_send).collect::<Vec<_>>(),
                ));
                let len = buf.borrow().len();
                MirValue::slice(buf, 0, len)
            }
            SendValue::Map(entries) => MirValue::map(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, MirValue::from_send(v)))
                    .collect(),
            ),
            SendValue::Tokens(cursor) => {
                MirValue::Tokens(std::rc::Rc::new(std::cell::RefCell::new(cursor)))
            }
            SendValue::Dyn { vtid, data } => MirValue::Dyn {
                vtid,
                data: Box::new(MirValue::from_send(*data)),
            },
            SendValue::Ptr { elems, index } => MirValue::ptr(
                std::rc::Rc::new(std::cell::RefCell::new(
                    elems.into_iter().map(MirValue::from_send).collect(),
                )),
                index,
            ),
        }
    }
}

