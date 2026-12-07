//! The game's compiled scripts (`.adc`: "ADCH005" in GT4, "ADCH007" in Spec II, with the same instructions): a header
//! naming the source file, then instructions, each a source line number, an opcode and its operands. Only what the editor needs is evaluated: a module's constants, written as
//! `name = [literal, ...]` or built with `name.push(literal)`; every other instruction is decoded and skipped.

use std::collections::HashMap;

type Result<T> = std::result::Result<T, String>;

/// A constant's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f32),
    Text(String),
    List(Vec<Value>),
}

impl Value {
    pub fn text(&self) -> Option<&str> {
        if let Value::Text(t) = self { Some(t) } else { None }
    }
    /// A list of texts (an empty list for anything else).
    pub fn texts(&self) -> Vec<String> {
        match self {
            Value::List(items) => items.iter().filter_map(|v| v.text().map(str::to_string)).collect(),
            _ => Vec::new(),
        }
    }
}

enum Op {
    Module(String),
    Text(String),
    Int(i32),
    Float(f32),
    /// A variable by its path; the last part is its name.
    Variable(String),
    Attribute(String),
    Call(u32),
    Array(u32),
    Assign,
    Eval,
    EndStatement,
    Other,
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let slice = self.data.get(self.at..self.at + n).ok_or("a game script is cut short")?;
        self.at += n;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn text(&mut self) -> Result<String> {
        let len = u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()) as usize;
        let bytes = self.bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
    fn texts(&mut self) -> Result<Vec<String>> {
        let n = self.u32()?;
        (0..n).map(|_| self.text()).collect()
    }

    fn op(&mut self) -> Result<Op> {
        let _line = self.u32()?;
        let code = self.u8()?;
        Ok(match code {
            0x00 => Op::Array(self.u32()?),
            0x01 => Op::Assign,
            0x02 | 0x04 | 0x05 | 0x1c | 0x21 | 0x22 => {
                self.text()?; // attribute or static definition, operator
                Op::Other
            }
            0x03 => Op::Attribute(self.text()?),
            0x06 => Op::Call(self.u32()?),
            0x07 => {
                self.text()?; // class name and bases
                self.texts()?;
                Op::Other
            }
            0x08 => Op::Eval,
            0x09 => Op::Float(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap())),
            0x0a | 0x14 => {
                // function or method: name, source, parameters, then three counts; its body follows inline
                self.text()?;
                self.text()?;
                self.texts()?;
                self.bytes(12)?;
                Op::Other
            }
            0x0b => {
                self.texts()?; // import path and name
                self.text()?;
                Op::Other
            }
            0x0c => Op::Int(self.u32()? as i32),
            0x0d | 0x0e | 0x0f | 0x10 | 0x12 | 0x13 | 0x19 | 0x1e => {
                self.u32()?; // jumps and counts
                Op::Other
            }
            0x15 => Op::Module(self.texts()?.into_iter().last().unwrap_or_default()),
            0x16 | 0x17 => Op::Other,
            0x18 => Op::EndStatement,
            0x1b => {
                self.u8()?;
                Op::Other
            }
            0x1d => Op::Text(self.text()?),
            0x24 => {
                let path = self.texts()?;
                self.u32()?; // the variable's slot
                Op::Variable(path.into_iter().last().unwrap_or_default())
            }
            other => return Err(format!("a game script has an unknown instruction {other:#04x} at {:#x}", self.at - 1)),
        })
    }
}

enum Slot {
    Value(Value),
    Variable(String),
    Push(String),
}

/// Every module constant, by `Module::name`.
pub fn constants(data: &[u8]) -> Result<HashMap<String, Value>> {
    if !matches!(data.get(..8), Some(b"ADCH005\0" | b"ADCH007\0")) {
        return Err("not a game script".into());
    }
    let mut r = Reader { data, at: 8 };
    r.text()?; // source file
    r.bytes(16)?;
    let mut module = String::new();
    let mut stack: Vec<Slot> = Vec::new();
    let mut out: HashMap<String, Value> = HashMap::new();
    while r.at < data.len() {
        match r.op()? {
            Op::Module(name) => {
                module = name;
                stack.clear();
            }
            Op::Text(t) => stack.push(Slot::Value(Value::Text(t))),
            Op::Int(n) => stack.push(Slot::Value(Value::Int(n))),
            Op::Float(f) => stack.push(Slot::Value(Value::Float(f))),
            Op::Variable(name) => stack.push(Slot::Variable(name)),
            Op::Eval => {}
            Op::Attribute(name) if name == "push" && matches!(stack.last(), Some(Slot::Variable(_))) => {
                let Some(Slot::Variable(v)) = stack.pop() else { unreachable!() };
                stack.push(Slot::Push(v));
            }
            Op::Array(n) => {
                let n = n as usize;
                let all_values = stack.len() >= n && stack[stack.len() - n..].iter().all(|s| matches!(s, Slot::Value(_)));
                if !all_values {
                    stack.clear();
                    continue;
                }
                let items = stack
                    .drain(stack.len() - n..)
                    .map(|s| if let Slot::Value(v) = s { v } else { unreachable!() })
                    .collect();
                stack.push(Slot::Value(Value::List(items)));
            }
            Op::Assign => match (stack.pop(), stack.pop()) {
                (Some(Slot::Value(v)), Some(Slot::Variable(name))) => {
                    out.insert(format!("{module}::{name}"), v);
                }
                _ => stack.clear(),
            },
            Op::Call(1) => match (stack.pop(), stack.pop()) {
                (Some(Slot::Value(v)), Some(Slot::Push(name))) => {
                    let list = out.entry(format!("{module}::{name}")).or_insert_with(|| Value::List(Vec::new()));
                    if let Value::List(items) = list {
                        items.push(v);
                    }
                }
                _ => stack.clear(),
            },
            Op::EndStatement | Op::Call(_) | Op::Attribute(_) | Op::Other => stack.clear(),
        }
    }
    Ok(out)
}
