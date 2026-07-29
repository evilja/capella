use std::{
    collections::{HashMap, VecDeque},
    time::{SystemTime, UNIX_EPOCH},
};

use wasmi::{Caller, Engine, Extern, Linker, Memory, Module, Store, TypedFunc, core::F64};

use super::Error;

const NAN_HEAD: u64 = 0x7ff8_0000;
const ACTION: &str = "_0x0000101A";

#[derive(Clone, Debug)]
enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Bytes(Vec<u8>),
    Object(Object),
    Function(Function),
    Ref(u32),
    Error(String),
}

#[derive(Clone, Debug)]
enum Object {
    Global(HashMap<String, Value>),
    Go,
    Generic(HashMap<String, Value>),
    Array(Vec<Value>),
    Navigator,
    UserAgentData,
    Location,
    Chrome,
    Promise(Result<Box<Value>, Box<Value>>),
    Console,
    Event {
        id: u32,
        this: Box<Value>,
        args: Vec<Value>,
        result: Box<Value>,
    },
}

#[derive(Clone, Debug)]
enum Function {
    ObjectConstructor,
    ArrayConstructor,
    GoWrapper(u32),
    Builtin,
}

#[derive(Debug)]
struct Callback {
    function_id: u32,
    argument: Value,
}

struct State {
    values: Vec<Option<Value>>,
    free_ids: Vec<u32>,
    pending_event: Option<u32>,
    callbacks: VecDeque<Callback>,
    action_manager: Option<u32>,
    unix_millis: f64,
}

impl State {
    fn new(unix_millis: f64) -> Self {
        let mut state = Self {
            values: vec![
                Some(Value::Number(f64::NAN)),
                Some(Value::Number(0.0)),
                Some(Value::Null),
                Some(Value::Bool(true)),
                Some(Value::Bool(false)),
                Some(Value::Object(Object::Global(HashMap::new()))),
                Some(Value::Object(Object::Go)),
            ],
            free_ids: Vec::new(),
            pending_event: None,
            callbacks: VecDeque::new(),
            action_manager: None,
            unix_millis,
        };

        let navigator = state.alloc(Value::Object(Object::Navigator));
        let user_agent_data = state.alloc(Value::Object(Object::UserAgentData));
        let location = state.alloc(Value::Object(Object::Location));
        let chrome = state.alloc(Value::Object(Object::Chrome));
        let console = state.alloc(Value::Object(Object::Console));

        state.set_global("Object", Value::Function(Function::ObjectConstructor));
        state.set_global("Array", Value::Function(Function::ArrayConstructor));
        state.set_global("navigator", Value::Ref(navigator));
        state.set_global("location", Value::Ref(location));
        state.set_global("chrome", Value::Ref(chrome));
        state.set_global("console", Value::Ref(console));
        state.set_property(navigator, "userAgentData", Value::Ref(user_agent_data));
        state
    }

    fn alloc(&mut self, value: Value) -> u32 {
        if let Some(id) = self.free_ids.pop() {
            self.values[id as usize] = Some(value);
            id
        } else {
            let id = self.values.len() as u32;
            self.values.push(Some(value));
            id
        }
    }

    fn set_global(&mut self, name: &str, value: Value) {
        self.set_property(5, name, value);
    }

    fn set_property(&mut self, id: u32, name: &str, value: Value) {
        let Some(Some(Value::Object(object))) = self.values.get_mut(id as usize) else {
            return;
        };

        match object {
            Object::Global(properties) | Object::Generic(properties) => {
                properties.insert(name.to_owned(), value);
            }
            Object::Event { result, .. } if name == "result" => **result = value,
            _ => {}
        }
    }

    fn referenced_id(reference: i64) -> u32 {
        reference as u64 as u32
    }

    fn value(&self, reference: i64) -> Value {
        let bits = reference as u64;
        let number = f64::from_bits(bits);

        if number == 0.0 {
            return Value::Undefined;
        }
        if !number.is_nan() {
            return Value::Number(number);
        }

        let id = Self::referenced_id(reference);
        self.values
            .get(id as usize)
            .and_then(Clone::clone)
            .unwrap_or(Value::Undefined)
    }

    fn resolved(&self, value: Value) -> Value {
        match value {
            Value::Ref(id) => self
                .values
                .get(id as usize)
                .and_then(Clone::clone)
                .map(|value| self.resolved(value))
                .unwrap_or(Value::Undefined),
            value => value,
        }
    }

    fn box_value(&mut self, value: Value) -> i64 {
        match value {
            Value::Undefined => 0,
            Value::Null => ((NAN_HEAD << 32) | 2) as i64,
            Value::Bool(true) => ((NAN_HEAD << 32) | 3) as i64,
            Value::Bool(false) => ((NAN_HEAD << 32) | 4) as i64,
            Value::Number(number) if number.is_nan() => (NAN_HEAD << 32) as i64,
            Value::Number(0.0) => ((NAN_HEAD << 32) | 1) as i64,
            Value::Number(number) => number.to_bits() as i64,
            Value::Ref(id) => self.box_id(id),
            value => {
                let id = self.alloc(value);
                self.box_id(id)
            }
        }
    }

    fn box_id(&self, id: u32) -> i64 {
        let flag = match self
            .values
            .get(id as usize)
            .and_then(|value| value.as_ref())
        {
            Some(Value::String(_)) => 2,
            Some(Value::Function(_)) => 4,
            _ => 1,
        };
        (((NAN_HEAD | flag) << 32) | id as u64) as i64
    }

    fn property(&self, reference: i64, name: &str) -> Value {
        let id = Self::referenced_id(reference);
        match self.resolved(self.value(reference)) {
            Value::Object(Object::Global(properties))
            | Value::Object(Object::Generic(properties)) => {
                properties.get(name).cloned().unwrap_or(Value::Undefined)
            }
            Value::Object(Object::Go) if name == "_pendingEvent" => self
                .pending_event
                .map(Value::Ref)
                .unwrap_or(Value::Undefined),
            Value::Object(Object::Navigator) => match name {
                "webdriver" => Value::Bool(false),
                "userAgent" => Value::String(
                    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
                     Chrome/137.0.0.0 Safari/537.36"
                        .to_owned(),
                ),
                "userAgentData" => self
                    .values
                    .iter()
                    .position(|value| matches!(value, Some(Value::Object(Object::UserAgentData))))
                    .map(|id| Value::Ref(id as u32))
                    .unwrap_or(Value::Undefined),
                _ => Value::Undefined,
            },
            Value::Object(Object::UserAgentData) if name == "getHighEntropyValues" => {
                Value::Function(Function::Builtin)
            }
            Value::Object(Object::Location) => match name {
                "protocol" => Value::String("https:".to_owned()),
                "hostname" => Value::String("openani.me".to_owned()),
                _ => Value::Undefined,
            },
            Value::Object(Object::Event {
                id,
                this,
                args,
                result,
            }) => match name {
                "id" => Value::Number(id as f64),
                "this" => *this,
                "args" => Value::Object(Object::Array(args)),
                "result" => *result,
                _ => Value::Undefined,
            },
            Value::Object(Object::Promise(_)) if matches!(name, "then" | "catch") => {
                Value::Function(Function::Builtin)
            }
            Value::Object(Object::Console) if name == "error" => Value::Function(Function::Builtin),
            _ => {
                let _ = id;
                Value::Undefined
            }
        }
    }

    fn assign_property(&mut self, reference: i64, name: &str, value: Value) {
        let id = Self::referenced_id(reference);
        if id == 5
            && name == "ActionManager"
            && let Value::Ref(action_manager) = value
        {
            self.action_manager = Some(action_manager);
            self.set_property(id, name, Value::Ref(action_manager));
            return;
        }

        if id == 6 && name == "_pendingEvent" {
            self.pending_event = match value {
                Value::Ref(id) => Some(id),
                _ => None,
            };
            return;
        }

        self.set_property(id, name, value);
    }

    fn array(
        &self,
        pointer: i32,
        length: i32,
        memory: Memory,
        caller: &Caller<'_, Self>,
    ) -> Vec<Value> {
        (0..length)
            .map(|index| {
                let mut bytes = [0_u8; 8];
                let offset = pointer as usize + index as usize * 8;
                if memory.read(caller, offset, &mut bytes).is_err() {
                    return Value::Undefined;
                }
                self.value(i64::from_le_bytes(bytes))
            })
            .collect()
    }

    fn stringify(&self, value: Value) -> String {
        match self.resolved(value) {
            Value::Undefined => "undefined".to_owned(),
            Value::Null => "null".to_owned(),
            Value::Bool(value) => value.to_string(),
            Value::Number(value) => value.to_string(),
            Value::String(value) | Value::Error(value) => value,
            Value::Bytes(value) => String::from_utf8_lossy(&value).into_owned(),
            Value::Object(_) => "[object Object]".to_owned(),
            Value::Function(_) => "function".to_owned(),
            Value::Ref(_) => unreachable!(),
        }
    }
}

pub(super) struct Runtime {
    store: Store<State>,
    resume: TypedFunc<(), ()>,
}

impl Runtime {
    pub(super) fn production(wasm: &[u8]) -> Result<Self, Error> {
        let unix_millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
            * 1_000.0;
        Self::at_time(wasm, unix_millis)
    }

    pub(super) fn at_time(wasm: &[u8], unix_millis: f64) -> Result<Self, Error> {
        let engine = Engine::default();
        let module = Module::new(&engine, wasm)?;
        let mut linker = Linker::new(&engine);
        define_imports(&mut linker)?;

        let mut store = Store::new(&engine, State::new(unix_millis));
        let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
        let start = instance
            .get_typed_func::<(), ()>(&store, "_start")
            .map_err(|_| Error::MissingExport("_start"))?;
        let resume = instance
            .get_typed_func::<(), ()>(&store, "resume")
            .map_err(|_| Error::MissingExport("resume"))?;

        start.call(&mut store, ())?;

        let mut runtime = Self { store, resume };
        runtime.drive_callbacks()?;
        Ok(runtime)
    }

    pub(super) fn proof(mut self, session_id: &str) -> Result<String, Error> {
        let action_manager = self
            .store
            .data()
            .action_manager
            .ok_or(Error::MissingActionManager)?;
        let action = match self
            .store
            .data()
            .values
            .get(action_manager as usize)
            .and_then(Clone::clone)
        {
            Some(Value::Object(Object::Generic(properties))) => properties.get(ACTION).cloned(),
            _ => None,
        }
        .ok_or(Error::MissingAction(ACTION))?;

        let function_id = match self.store.data().resolved(action) {
            Value::Function(Function::GoWrapper(id)) => id,
            _ => return Err(Error::MissingAction(ACTION)),
        };

        let result = self.invoke(
            function_id,
            Value::Ref(action_manager),
            vec![Value::String(session_id.to_owned())],
        )?;
        match self.store.data().resolved(result) {
            Value::String(proof) => Ok(proof),
            _ => Err(Error::InvalidProof),
        }
    }

    fn drive_callbacks(&mut self) -> Result<(), Error> {
        while let Some(callback) = self.store.data_mut().callbacks.pop_front() {
            self.invoke(
                callback.function_id,
                Value::Undefined,
                vec![callback.argument],
            )?;
        }
        Ok(())
    }

    fn invoke(&mut self, function_id: u32, this: Value, args: Vec<Value>) -> Result<Value, Error> {
        let event = self.store.data_mut().alloc(Value::Object(Object::Event {
            id: function_id,
            this: Box::new(this),
            args,
            result: Box::new(Value::Undefined),
        }));
        self.store.data_mut().pending_event = Some(event);
        self.resume.call(&mut self.store, ())?;

        let result = match self
            .store
            .data()
            .values
            .get(event as usize)
            .and_then(Clone::clone)
        {
            Some(Value::Object(Object::Event { result, .. })) => *result,
            _ => Value::Undefined,
        };
        Ok(result)
    }
}

fn define_imports(linker: &mut Linker<State>) -> Result<(), wasmi::Error> {
    linker.func_wrap("gojs", "runtime.ticks", |caller: Caller<'_, State>| {
        F64::from(caller.data().unix_millis)
    })?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_write",
        |mut caller: Caller<'_, State>, _fd: i32, iovs: i32, count: i32, written: i32| {
            let Some(memory) = memory(&caller) else {
                return 8_i32;
            };
            let mut total = 0_u32;
            for index in 0..count {
                let mut iov = [0_u8; 8];
                if memory
                    .read(&caller, iovs as usize + index as usize * 8, &mut iov)
                    .is_err()
                {
                    return 8;
                }
                total = total.saturating_add(u32::from_le_bytes(iov[4..8].try_into().unwrap()));
            }
            let _ = memory.write(&mut caller, written as usize, &total.to_le_bytes());
            0
        },
    )?;

    linker.func_wrap(
        "wasi_snapshot_preview1",
        "random_get",
        |mut caller: Caller<'_, State>, pointer: i32, length: i32| {
            let Some(memory) = memory(&caller) else {
                return 8_i32;
            };
            let mut bytes = vec![0_u8; length.max(0) as usize];
            if getrandom::getrandom(&mut bytes).is_err() {
                return 29;
            }
            if memory.write(&mut caller, pointer as usize, &bytes).is_err() {
                return 21;
            }
            0
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueGet",
        |mut caller: Caller<'_, State>, reference: i64, pointer: i32, length: i32| {
            let name = read_string(&caller, pointer, length);
            let value = caller.data().property(reference, &name);
            caller.data_mut().box_value(value)
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valuePrepareString",
        |mut caller: Caller<'_, State>, output: i32, reference: i64| {
            let Some(memory) = memory(&caller) else {
                return;
            };
            let string = caller.data().stringify(caller.data().value(reference));
            let bytes = string.into_bytes();
            let length = bytes.len() as i32;
            let reference = caller.data_mut().box_value(Value::Bytes(bytes));
            let _ = memory.write(&mut caller, output as usize, &reference.to_le_bytes());
            let _ = memory.write(&mut caller, output as usize + 8, &length.to_le_bytes());
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueLoadString",
        |mut caller: Caller<'_, State>,
         reference: i64,
         pointer: i32,
         length: i32,
         _capacity: i32| {
            let Some(memory) = memory(&caller) else {
                return;
            };
            let bytes = match caller.data().resolved(caller.data().value(reference)) {
                Value::Bytes(bytes) => bytes,
                Value::String(string) => string.into_bytes(),
                _ => Vec::new(),
            };
            let end = bytes.len().min(length.max(0) as usize);
            let _ = memory.write(&mut caller, pointer as usize, &bytes[..end]);
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.finalizeRef",
        |_caller: Caller<'_, State>, _reference: i64| {},
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueSetIndex",
        |mut caller: Caller<'_, State>, reference: i64, index: i32, value: i64| {
            let id = State::referenced_id(reference);
            let value = caller.data().value(value);
            if let Some(Some(Value::Object(Object::Array(values)))) =
                caller.data_mut().values.get_mut(id as usize)
                && index >= 0
            {
                let index = index as usize;
                if values.len() <= index {
                    values.resize(index + 1, Value::Undefined);
                }
                values[index] = value;
            }
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.stringVal",
        |mut caller: Caller<'_, State>, pointer: i32, length: i32| {
            let value = Value::String(read_string(&caller, pointer, length));
            caller.data_mut().box_value(value)
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueSet",
        |mut caller: Caller<'_, State>, reference: i64, pointer: i32, length: i32, value: i64| {
            let name = read_string(&caller, pointer, length);
            let raw_id = State::referenced_id(value);
            let value = match caller.data().value(value) {
                Value::Object(_) | Value::Function(_) | Value::Bytes(_) | Value::String(_) => {
                    Value::Ref(raw_id)
                }
                value => value,
            };
            caller.data_mut().assign_property(reference, &name, value);
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueNew",
        |mut caller: Caller<'_, State>,
         output: i32,
         constructor: i64,
         args_pointer: i32,
         args_length: i32,
         _args_capacity: i32| {
            let Some(memory) = memory(&caller) else {
                return;
            };
            let args = caller
                .data()
                .array(args_pointer, args_length, memory, &caller);
            let value = match caller.data().resolved(caller.data().value(constructor)) {
                Value::Function(Function::ObjectConstructor) => {
                    Value::Object(Object::Generic(HashMap::new()))
                }
                Value::Function(Function::ArrayConstructor) => {
                    let length = args
                        .first()
                        .and_then(|value| match caller.data().resolved(value.clone()) {
                            Value::Number(length) => Some(length.max(0.0) as usize),
                            _ => None,
                        })
                        .unwrap_or_default();
                    Value::Object(Object::Array(vec![Value::Undefined; length]))
                }
                _ => Value::Error("not a constructor".to_owned()),
            };
            let reference = caller.data_mut().box_value(value);
            let _ = memory.write(&mut caller, output as usize, &reference.to_le_bytes());
            let _ = memory.write(&mut caller, output as usize + 8, &[1]);
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueLength",
        |caller: Caller<'_, State>, reference: i64| match caller
            .data()
            .resolved(caller.data().value(reference))
        {
            Value::Object(Object::Array(values)) => values.len() as i32,
            Value::String(value) => value.len() as i32,
            Value::Bytes(value) => value.len() as i32,
            _ => 0,
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueIndex",
        |mut caller: Caller<'_, State>, reference: i64, index: i32| {
            let value = match caller.data().resolved(caller.data().value(reference)) {
                Value::Object(Object::Array(values)) if index >= 0 => values
                    .get(index as usize)
                    .cloned()
                    .unwrap_or(Value::Undefined),
                _ => Value::Undefined,
            };
            caller.data_mut().box_value(value)
        },
    )?;

    linker.func_wrap(
        "gojs",
        "syscall/js.valueCall",
        |mut caller: Caller<'_, State>,
         output: i32,
         receiver: i64,
         method_pointer: i32,
         method_length: i32,
         args_pointer: i32,
         args_length: i32,
         _args_capacity: i32| {
            let Some(memory) = memory(&caller) else {
                return;
            };
            let method = read_string(&caller, method_pointer, method_length);
            let args = caller
                .data()
                .array(args_pointer, args_length, memory, &caller);
            let receiver_value = caller.data().resolved(caller.data().value(receiver));

            let value = match (receiver_value, method.as_str()) {
                (Value::Object(Object::Global(_)), "fetch") => Value::Object(Object::Promise(Err(
                    Box::new(Value::Error("network unavailable".to_owned())),
                ))),
                (Value::Object(Object::Go), "_makeFuncWrapper") => {
                    let id = args
                        .first()
                        .and_then(|value| match caller.data().resolved(value.clone()) {
                            Value::Number(id) => Some(id as u32),
                            _ => None,
                        })
                        .unwrap_or_default();
                    Value::Function(Function::GoWrapper(id))
                }
                (Value::Object(Object::Promise(outcome)), "then") => match outcome {
                    Ok(argument) => {
                        if let Some(Value::Function(Function::GoWrapper(function_id))) = args
                            .first()
                            .map(|value| caller.data().resolved(value.clone()))
                        {
                            caller.data_mut().callbacks.push_back(Callback {
                                function_id,
                                argument: *argument,
                            });
                        }
                        Value::Object(Object::Promise(Ok(Box::new(Value::Undefined))))
                    }
                    Err(error) => Value::Object(Object::Promise(Err(error))),
                },
                (Value::Object(Object::Promise(outcome)), "catch") => match outcome {
                    Ok(value) => Value::Object(Object::Promise(Ok(value))),
                    Err(argument) => {
                        if let Some(Value::Function(Function::GoWrapper(function_id))) = args
                            .first()
                            .map(|value| caller.data().resolved(value.clone()))
                        {
                            caller.data_mut().callbacks.push_back(Callback {
                                function_id,
                                argument: *argument,
                            });
                        }
                        Value::Object(Object::Promise(Ok(Box::new(Value::Undefined))))
                    }
                },
                (Value::Object(Object::UserAgentData), "getHighEntropyValues") => {
                    let mut properties = HashMap::new();
                    properties.insert("architecture".to_owned(), Value::String("x86".to_owned()));
                    properties.insert("model".to_owned(), Value::String(String::new()));
                    properties.insert(
                        "platformVersion".to_owned(),
                        Value::String("6.8.0".to_owned()),
                    );
                    properties.insert(
                        "uaFullVersion".to_owned(),
                        Value::String("137.0.0.0".to_owned()),
                    );
                    properties.insert("bitness".to_owned(), Value::String("64".to_owned()));
                    Value::Object(Object::Promise(Ok(Box::new(Value::Object(
                        Object::Generic(properties),
                    )))))
                }
                (Value::Object(Object::Console), "error") => Value::Undefined,
                _ => Value::Error(format!("{method} is not a function")),
            };

            let reference = caller.data_mut().box_value(value);
            let _ = memory.write(&mut caller, output as usize, &reference.to_le_bytes());
            let _ = memory.write(&mut caller, output as usize + 8, &[1]);
        },
    )?;

    Ok(())
}

fn memory(caller: &Caller<'_, State>) -> Option<Memory> {
    caller.get_export("memory").and_then(Extern::into_memory)
}

fn read_string(caller: &Caller<'_, State>, pointer: i32, length: i32) -> String {
    let Some(memory) = memory(caller) else {
        return String::new();
    };
    let mut bytes = vec![0_u8; length.max(0) as usize];
    if memory.read(caller, pointer as usize, &mut bytes).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
