//! Account actions done before logging in, like the Java client's
//! RegisterUserDialog / ResetPasswordDialog: open the transport, make one
//! `auth*` call with the transport's session id, disconnect.

use anyhow::{anyhow, Context, Result};
use javaser::{FromJava, Value};
use xmage_proto::server_methods as m;

use crate::{open_remote, remote_err, ConnectOptions};

fn one_call(opts: &ConnectOptions, method: &m::Method, args: impl FnOnce(&str) -> Vec<Value>) -> Result<bool> {
    let (remote, _events) = open_remote(opts)?;
    let params = args(&remote.csid);
    let r = remote.invoke(method.name, params, method.signature).map_err(remote_err);
    remote.disconnect();
    let v = r.with_context(|| method.name.to_string())?;
    Ok(bool::from_java(&v).unwrap_or(false))
}

/// `authRegister(sessionId, user, password, email)`. Uses `opts.user` / `opts.password`.
/// The server mails a confirmation or refuses with a message (e.g. registration disabled).
pub fn register(opts: &ConnectOptions, email: &str) -> Result<()> {
    let ok = one_call(opts, &m::auth_register::METHOD, |sid| {
        vec![Value::string(sid), Value::string(&opts.user), Value::string(&opts.password), Value::string(email)]
    })?;
    if ok { Ok(()) } else { Err(anyhow!("the server did not accept the registration")) }
}

/// `authSendTokenToEmail(sessionId, email)`: mail a password-reset token.
pub fn send_reset_token(opts: &ConnectOptions, email: &str) -> Result<()> {
    let ok = one_call(opts, &m::auth_send_token_to_email::METHOD, |sid| vec![Value::string(sid), Value::string(email)])?;
    if ok { Ok(()) } else { Err(anyhow!("the server could not send a reset token")) }
}

/// `authResetPassword(sessionId, email, token, newPassword)`.
pub fn reset_password(opts: &ConnectOptions, email: &str, token: &str, new_password: &str) -> Result<()> {
    let ok = one_call(opts, &m::auth_reset_password::METHOD, |sid| {
        vec![Value::string(sid), Value::string(email), Value::string(token), Value::string(new_password)]
    })?;
    if ok { Ok(()) } else { Err(anyhow!("the server did not accept the token")) }
}
