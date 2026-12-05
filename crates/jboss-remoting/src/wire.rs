//! JBoss Remoting 2.5.4 serializable wire classes. Descriptors were taken from
//! traffic between the stock XMage client and server (jboss-remoting is frozen,
//! so these never change).

use javaser::flags::*;
use javaser::{jdk, ClassDesc, FieldDesc, Object, Value};
use std::sync::{Arc, OnceLock};

const SER: u8 = SC_SERIALIZABLE;

macro_rules! desc_fn {
    ($fn_name:ident, $build:expr) => {
        pub fn $fn_name() -> Arc<ClassDesc> {
            static D: OnceLock<Arc<ClassDesc>> = OnceLock::new();
            D.get_or_init(|| $build).clone()
        }
    };
}

desc_fn!(
    invocation_request_desc,
    ClassDesc::new(
        "org.jboss.remoting.InvocationRequest",
        -6719842238864057289,
        SER,
        vec![
            FieldDesc::obj("arg", "Ljava/lang/Object;"),
            FieldDesc::obj("locator", "Lorg/jboss/remoting/InvokerLocator;"),
            FieldDesc::obj("requestPayload", "Ljava/util/Map;"),
            FieldDesc::obj("returnPayload", "Ljava/util/Map;"),
            FieldDesc::obj("sessionId", "Ljava/lang/String;"),
            FieldDesc::obj("subsystem", "Ljava/lang/String;"),
        ],
        None
    )
);
desc_fn!(
    invocation_response_desc,
    ClassDesc::new(
        "org.jboss.remoting.InvocationResponse",
        1324503813652865685,
        SER,
        vec![
            FieldDesc::prim("isException", b'Z'),
            FieldDesc::obj("payload", "Ljava/util/Map;"),
            FieldDesc::obj("result", "Ljava/lang/Object;"),
            FieldDesc::obj("sessionId", "Ljava/lang/String;"),
        ],
        None
    )
);
desc_fn!(
    remote_invocation_desc,
    ClassDesc::new(
        "org.jboss.remoting.invocation.RemoteInvocation",
        -5420149048705763388,
        SER,
        vec![FieldDesc::obj("methodName", "Ljava/lang/String;"), FieldDesc::obj("params", "[Ljava/lang/Object;")],
        None
    )
);
desc_fn!(
    name_based_invocation_desc,
    ClassDesc::new(
        "org.jboss.remoting.invocation.NameBasedInvocation",
        -6507163932605308471,
        SER,
        vec![FieldDesc::obj("sig", "[Ljava/lang/String;")],
        Some(remote_invocation_desc())
    )
);
desc_fn!(
    internal_invocation_desc,
    ClassDesc::new("org.jboss.remoting.invocation.InternalInvocation", 2629656457294678240, SER, vec![], Some(remote_invocation_desc()))
);
desc_fn!(
    home_desc,
    ClassDesc::new(
        "org.jboss.remoting.Home",
        8267821565540095027,
        SER,
        vec![FieldDesc::prim("port", b'I'), FieldDesc::obj("host", "Ljava/lang/String;")],
        None
    )
);
desc_fn!(
    invoker_locator_desc,
    ClassDesc::new(
        "org.jboss.remoting.InvokerLocator",
        -4977622166779282521,
        SER,
        vec![
            FieldDesc::prim("port", b'I'),
            FieldDesc::obj("connectHomes", "Ljava/util/ArrayList;"),
            FieldDesc::obj("homeInUse", "Lorg/jboss/remoting/Home;"),
            FieldDesc::obj("homes", "Ljava/util/ArrayList;"),
            FieldDesc::obj("host", "Ljava/lang/String;"),
            FieldDesc::obj("originalURL", "Ljava/lang/String;"),
            FieldDesc::obj("parameters", "Ljava/util/Map;"),
            FieldDesc::obj("path", "Ljava/lang/String;"),
            FieldDesc::obj("protocol", "Ljava/lang/String;"),
            FieldDesc::obj("query", "Ljava/lang/String;"),
            FieldDesc::obj("uri", "Ljava/lang/String;"),
        ],
        None
    )
);
desc_fn!(
    client_holder_desc,
    ClassDesc::new(
        "org.jboss.remoting.ClientHolder",
        -8790816357236262756,
        SER,
        vec![FieldDesc::prim("leasePeriod", b'J'), FieldDesc::obj("config", "Ljava/util/Map;"), FieldDesc::obj("sessionId", "Ljava/lang/String;")],
        None
    )
);
desc_fn!(
    tree_map_desc,
    ClassDesc::new(
        "java.util.TreeMap",
        919286545866124006,
        SER | SC_WRITE_METHOD,
        vec![FieldDesc::obj("comparator", "Ljava/util/Comparator;")],
        None
    )
);

desc_fn!(
    oneway_invocation_desc,
    ClassDesc::new("org.jboss.remoting.invocation.OnewayInvocation", -5957766205400999538, SER, vec![], Some(remote_invocation_desc()))
);
desc_fn!(
    callback_desc,
    ClassDesc::new("org.jboss.remoting.callback.Callback", -9196653590434634454, SER, vec![], Some(invocation_request_desc()))
);
desc_fn!(
    throwable_desc,
    ClassDesc::new(
        "java.lang.Throwable",
        -3042686055658047285,
        SER | SC_WRITE_METHOD,
        vec![
            FieldDesc::obj("cause", "Ljava/lang/Throwable;"),
            FieldDesc::obj("detailMessage", "Ljava/lang/String;"),
            FieldDesc::obj("stackTrace", "[Ljava/lang/StackTraceElement;"),
            FieldDesc::obj("suppressedExceptions", "Ljava/util/List;"),
        ],
        None
    )
);
desc_fn!(exception_desc, ClassDesc::new("java.lang.Exception", -3387516993124229948, SER, vec![], Some(throwable_desc())));
desc_fn!(runtime_exception_desc, ClassDesc::new("java.lang.RuntimeException", -7034897190745766939, SER, vec![], Some(exception_desc())));
desc_fn!(
    reflective_operation_exception_desc,
    ClassDesc::new("java.lang.ReflectiveOperationException", 123456789, SER, vec![], Some(exception_desc()))
);
desc_fn!(
    invocation_target_exception_desc,
    ClassDesc::new(
        "java.lang.reflect.InvocationTargetException",
        4085088731926701167,
        SER,
        vec![FieldDesc::obj("target", "Ljava/lang/Throwable;")],
        Some(reflective_operation_exception_desc())
    )
);
desc_fn!(mage_exception_desc, ClassDesc::new("mage.MageException", 8340806803178193696, SER, vec![], Some(exception_desc())));
desc_fn!(stack_trace_array_desc, ClassDesc::new("[Ljava.lang.StackTraceElement;", 163864874655228473, SER, vec![], None));
desc_fn!(empty_list_desc, ClassDesc::new("java.util.Collections$EmptyList", 8842843931221139166, SER, vec![], None));

/// A throwable of the given class with a message, empty stack trace and no cause.
pub fn throwable(desc: &Arc<ClassDesc>, message: &str, extra: Vec<(&str, Value)>) -> Value {
    let mut fields = vec![
        ("cause", Value::Null),
        ("detailMessage", s(message)),
        (
            "stackTrace",
            Value::Array(Arc::new(javaser::Array { class: stack_trace_array_desc(), elems: javaser::ArrayData::Object(vec![]) })),
        ),
        ("suppressedExceptions", Value::object(Object::with_fields(&empty_list_desc(), vec![]))),
    ];
    fields.extend(extra);
    Value::object(Object::with_fields(desc, fields))
}

/// `new MageException(msg)` wrapped like a reflective call result
/// (`InvocationTargetException(target=MageException)`), which TransporterClient unwraps.
pub fn mage_exception(message: &str) -> Value {
    let target = throwable(&mage_exception_desc(), message, vec![]);
    throwable(&invocation_target_exception_desc(), "", vec![("target", target)])
}

/// `new RuntimeException(msg)` (for JBoss-level failures).
pub fn runtime_exception(message: &str) -> Value {
    throwable(&runtime_exception_desc(), message, vec![])
}

/// Best-effort "Class: message" for a Throwable value, unwrapping InvocationTargetException.
pub fn describe_throwable(v: &Value) -> (String, String) {
    let mut cur = v;
    if let Some(t) = v.field("target") {
        if !t.is_null() {
            cur = t;
        }
    }
    let class = cur.class_name().unwrap_or("?").to_string();
    let msg = cur.field("detailMessage").and_then(|m| m.as_str()).unwrap_or("").to_string();
    (class, msg)
}

/// The server-side oneway push of a callback object (what ServerInvokerCallbackHandler sends).
pub fn callback_push(session_id: &str, callback_object: Value, server_locator: Value) -> Value {
    let cb = Value::object(Object::with_fields(
        &callback_desc(),
        vec![("arg", callback_object), ("returnPayload", jdk::hash_map(vec![(s("server_locator"), server_locator)]))],
    ));
    let inner = internal_invocation("handleCallback", Some(vec![cb]));
    let oneway = Value::object(Object::with_fields(
        &oneway_invocation_desc(),
        vec![("methodName", Value::Null), ("params", jdk::object_array(vec![inner]))],
    ));
    InvocationRequest {
        session_id: Some(session_id.to_string()),
        subsystem: Some(crate::CALLBACK_SUBSYSTEM.into()),
        arg: oneway,
        request_payload: string_map(&[("oneway", "true")]),
        ..Default::default()
    }
    .to_value()
}

/// Extract the callback object from a pushed `handleCallback` request (any nesting of
/// OnewayInvocation / InternalInvocation / Callback).
pub fn callback_object(req: &InvocationRequest) -> Option<Value> {
    fn dig(v: &Value) -> Option<Value> {
        let o = v.as_object()?;
        if o.class.is_a("org.jboss.remoting.InvocationRequest") {
            // A Callback: the payload object is its `arg`.
            return o.get("arg").cloned();
        }
        if o.class.is_a("org.jboss.remoting.invocation.RemoteInvocation") {
            let params = o.get("params").and_then(jdk::array_elements)?;
            return params.iter().find_map(dig);
        }
        None
    }
    dig(&req.arg)
}

/// Every descriptor defined here (to seed a registry).
pub fn all_descs() -> Vec<Arc<ClassDesc>> {
    vec![
        invocation_request_desc(),
        invocation_response_desc(),
        remote_invocation_desc(),
        name_based_invocation_desc(),
        internal_invocation_desc(),
        home_desc(),
        invoker_locator_desc(),
        client_holder_desc(),
        tree_map_desc(),
        oneway_invocation_desc(),
        callback_desc(),
        throwable_desc(),
        exception_desc(),
        runtime_exception_desc(),
        reflective_operation_exception_desc(),
        invocation_target_exception_desc(),
        mage_exception_desc(),
        stack_trace_array_desc(),
        empty_list_desc(),
    ]
}

/// `new ClientHolder(sessionId, leasePeriod, config)`.
pub fn client_holder(session_id: &str, lease_period: i64, config: &[(&str, &str)]) -> Value {
    Value::object(Object::with_fields(
        &client_holder_desc(),
        vec![("leasePeriod", Value::Long(lease_period)), ("config", string_map(config)), ("sessionId", s(session_id))],
    ))
}

fn s(v: &str) -> Value {
    Value::string(v)
}
fn opt_s(v: Option<&str>) -> Value {
    v.map(Value::string).unwrap_or(Value::Null)
}

/// `java.util.TreeMap` of string pairs (sorted, as TreeMap iterates).
pub fn tree_map(mut entries: Vec<(String, String)>) -> Value {
    entries.sort();
    let mut o = Object::with_fields(&tree_map_desc(), vec![]);
    let mut ann = vec![javaser::Content::Block((entries.len() as i32).to_be_bytes().to_vec())];
    for (k, v) in entries {
        ann.push(javaser::Content::Value(s(&k)));
        ann.push(javaser::Content::Value(s(&v)));
    }
    o.data[0].annotation = ann;
    Value::object(o)
}

/// `java.util.HashMap<String,String>` (pass an empty vec for an empty map).
pub fn string_map(entries: &[(&str, &str)]) -> Value {
    jdk::hash_map(entries.iter().map(|(k, v)| (s(k), s(v))).collect())
}

/// Look up a string-keyed entry in any Java map value.
pub fn map_get<'a>(entries: &'a [(Value, Value)], key: &str) -> Option<&'a Value> {
    entries.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v)
}

// ---- InvocationRequest / Response ---------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct InvocationRequest {
    pub session_id: Option<String>,
    pub subsystem: Option<String>,
    pub arg: Value,
    pub request_payload: Value,
    pub return_payload: Value,
    pub locator: Value,
}

impl InvocationRequest {
    pub fn to_value(&self) -> Value {
        Value::object(Object::with_fields(
            &invocation_request_desc(),
            vec![
                ("arg", self.arg.clone()),
                ("locator", self.locator.clone()),
                ("requestPayload", self.request_payload.clone()),
                ("returnPayload", self.return_payload.clone()),
                ("sessionId", opt_s(self.session_id.as_deref())),
                ("subsystem", opt_s(self.subsystem.as_deref())),
            ],
        ))
    }

    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        if o.class.name != "org.jboss.remoting.InvocationRequest" {
            return None;
        }
        let get = |n: &str| o.get(n).cloned().unwrap_or(Value::Null);
        Some(InvocationRequest {
            session_id: o.get("sessionId").and_then(|v| v.as_str()).map(str::to_string),
            subsystem: o.get("subsystem").and_then(|v| v.as_str()).map(str::to_string),
            arg: get("arg"),
            request_payload: get("requestPayload"),
            return_payload: get("returnPayload"),
            locator: get("locator"),
        })
    }

    /// Request payload as string-keyed pairs (empty if none).
    pub fn payload_entries(&self) -> Vec<(Value, Value)> {
        jdk::map_entries(&self.request_payload).unwrap_or_default()
    }

    pub fn payload_str(&self, key: &str) -> Option<String> {
        map_get(&self.payload_entries(), key).and_then(|v| v.as_str()).map(str::to_string)
    }
}

#[derive(Clone, Debug, Default)]
pub struct InvocationResponse {
    pub session_id: Option<String>,
    pub result: Value,
    pub is_exception: bool,
    pub payload: Value,
}

impl InvocationResponse {
    pub fn ok(session_id: Option<String>, result: Value) -> Self {
        InvocationResponse { session_id, result, is_exception: false, payload: Value::Null }
    }

    pub fn exception(session_id: Option<String>, throwable: Value) -> Self {
        InvocationResponse { session_id, result: throwable, is_exception: true, payload: Value::Null }
    }

    pub fn to_value(&self) -> Value {
        Value::object(Object::with_fields(
            &invocation_response_desc(),
            vec![
                ("isException", Value::Bool(self.is_exception)),
                ("payload", self.payload.clone()),
                ("result", self.result.clone()),
                ("sessionId", opt_s(self.session_id.as_deref())),
            ],
        ))
    }

    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        if o.class.name != "org.jboss.remoting.InvocationResponse" {
            return None;
        }
        Some(InvocationResponse {
            session_id: o.get("sessionId").and_then(|v| v.as_str()).map(str::to_string),
            result: o.get("result").cloned().unwrap_or(Value::Null),
            is_exception: o.get("isException").and_then(|v| v.as_bool()).unwrap_or(false),
            payload: o.get("payload").cloned().unwrap_or(Value::Null),
        })
    }
}

// ---- invocations ---------------------------------------------------------------

/// `new NameBasedInvocation(method, params, signature)` as built by TransporterClient.
pub fn name_based_invocation(method: &str, params: Vec<Value>, sig: &[&str]) -> Value {
    let params = if params.is_empty() { Value::Null } else { jdk::object_array(params.iter().map(jdk::boxed).collect()) };
    Value::object(Object::with_fields(
        &name_based_invocation_desc(),
        vec![("methodName", s(method)), ("params", params), ("sig", jdk::string_array(sig))],
    ))
}

/// `new InternalInvocation(method, params)`.
pub fn internal_invocation(method: &str, params: Option<Vec<Value>>) -> Value {
    let params = params.map(jdk::object_array).unwrap_or(Value::Null);
    Value::object(Object::with_fields(&internal_invocation_desc(), vec![("methodName", s(method)), ("params", params)]))
}

/// Method name and parameters of a NameBasedInvocation / InternalInvocation.
pub fn invocation_parts(v: &Value) -> Option<(String, Vec<Value>)> {
    let o = v.as_object()?;
    if !o.class.is_a("org.jboss.remoting.invocation.RemoteInvocation") {
        return None;
    }
    let name = o.get("methodName")?.as_str()?.to_string();
    let params = o.get("params").and_then(jdk::array_elements).unwrap_or_default();
    Some((name, params))
}

// ---- InvokerLocator ------------------------------------------------------------

/// A parsed `InvokerLocator` (`protocol://host:port/path?query`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Locator {
    pub protocol: Option<String>,
    pub host: String,
    pub port: i32,
    pub path: String,
    pub params: Vec<(String, String)>,
}

impl Locator {
    pub fn parse(uri: &str) -> Option<Locator> {
        let (proto, rest) = uri.split_once("://")?;
        let (hostport, tail) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let (host, port) = hostport.rsplit_once(':').map(|(h, p)| (h, p.parse().unwrap_or(-1))).unwrap_or((hostport, -1));
        let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
        let params = query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (k.to_string(), v.to_string())
            })
            .collect();
        Some(Locator {
            protocol: if proto == "null" { None } else { Some(proto.to_string()) },
            host: host.to_string(),
            port,
            path: path.to_string(),
            params,
        })
    }

    pub fn query(&self) -> String {
        self.params.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
    }

    pub fn uri(&self) -> String {
        format!(
            "{}://{}:{}{}?{}",
            self.protocol.as_deref().unwrap_or("null"),
            self.host,
            self.port,
            if self.path.is_empty() { "/" } else { &self.path },
            self.query()
        )
    }

    pub fn param(&self, k: &str) -> Option<&str> {
        self.params.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.as_str())
    }

    pub fn to_value(&self) -> Value {
        let home = Value::object(Object::with_fields(&home_desc(), vec![("port", Value::Int(self.port)), ("host", s(&self.host))]));
        let uri = self.uri();
        let q = self.query();
        Value::object(Object::with_fields(
            &invoker_locator_desc(),
            vec![
                ("port", Value::Int(self.port)),
                ("connectHomes", jdk::array_list(vec![home.clone()])),
                ("homeInUse", home.clone()),
                ("homes", jdk::array_list(vec![home])),
                ("host", s(&self.host)),
                ("originalURL", s(&uri)),
                ("parameters", tree_map(self.params.clone())),
                ("path", s(&self.path)),
                ("protocol", opt_s(self.protocol.as_deref())),
                ("query", if q.is_empty() { Value::Null } else { s(&q) }),
                ("uri", s(&uri)),
            ],
        ))
    }

    pub fn from_value(v: &Value) -> Option<Locator> {
        let o = v.as_object()?;
        let uri = o.get("uri").and_then(|u| u.as_str())?;
        Locator::parse(uri)
    }
}
