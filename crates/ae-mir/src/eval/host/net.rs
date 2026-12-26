//! TCP/UDP builtins for the MIR host adapter.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};

use super::{as_int, as_str, need, wrap_result};
use crate::eval::{MirEvalError, MirValue};
use crate::ir::{BasicBlockId, Body, Place};

pub(crate) enum NetHandle {
    Listener(TcpListener),
    Stream(TcpStream),
    Udp(UdpSocket),
}

pub(super) fn dispatch(
    host: &mut super::BuiltinHost,
    body: &Body,
    dest: &Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<Option<MirValue>, MirEvalError> {
    Ok(Some(match name {
        "tcp_listen" => {
            let port = as_int(block, need(block, args, 0, name)?)? as u16;
            let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| trap(block, e))?;
            MirValue::i64(push(host, NetHandle::Listener(listener)))
        }
        "tcp_accept" => {
            let id = net_id(block, need(block, args, 0, name)?)?;
            let listener = {
                let inner = host.lock();
                match inner.net.get(id).and_then(|h| h.as_ref()) {
                    Some(NetHandle::Listener(listener)) => {
                        listener.try_clone().map_err(|e| trap(block, e))?
                    }
                    _ => return Err(trap(block, "tcp_accept on a closed handle")),
                }
            };
            let stream = listener.accept().map_err(|e| trap(block, e))?.0;
            MirValue::i64(push(host, NetHandle::Stream(stream)))
        }
        "tcp_connect" => {
            let host_name = resolve_ipv4(block, &as_str(block, need(block, args, 0, name)?)?)?;
            let port = as_int(block, need(block, args, 1, name)?)? as u16;
            let stream = TcpStream::connect((host_name, port)).map_err(|e| trap(block, net_err(&e)))?;
            MirValue::i64(push(host, NetHandle::Stream(stream)))
        }
        "tcp_send" => {
            let data = as_str(block, need(block, args, 1, name)?)?;
            let mut stream = clone_stream(host, block, need(block, args, 0, name)?)?;
            stream.write_all(data.as_bytes()).map_err(|e| trap(block, e))?;
            MirValue::i64(data.len() as i64)
        }
        "tcp_recv" | "tcp_recv_exact" => {
            let limit = as_int(block, need(block, args, 1, name)?)? as usize;
            let mut stream = clone_stream(host, block, need(block, args, 0, name)?)?;
            let mut buf = vec![0u8; limit.max(1)];
            let n = if name == "tcp_recv_exact" {
                stream.read_exact(&mut buf).map_err(|e| trap(block, e))?;
                buf.len()
            } else {
                stream.read(&mut buf).map_err(|e| trap(block, e))?
            };
            MirValue::String(String::from_utf8_lossy(&buf[..n]).into_owned())
        }
        "tcp_recv_timeout" => {
            let limit = as_int(block, need(block, args, 1, name)?)? as usize;
            let wait = as_int(block, need(block, args, 2, name)?)? as u64;
            let mut stream = clone_stream(host, block, need(block, args, 0, name)?)?;
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(wait)));
            let mut buf = vec![0u8; limit.max(1)];
            match stream.read(&mut buf) {
                Ok(n) => wrap_result(
                    body,
                    dest,
                    block,
                    true,
                    MirValue::String(String::from_utf8_lossy(&buf[..n]).into_owned()),
                )?,
                Err(err) => wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String(net_err(&err)),
                )?,
            }
        }
        "tcp_port" => {
            let id = net_id(block, need(block, args, 0, name)?)?;
            let inner = host.lock();
            let port = match inner.net.get(id).and_then(|h| h.as_ref()) {
                Some(NetHandle::Listener(l)) => l.local_addr().ok().map(|a| a.port()),
                Some(NetHandle::Stream(s)) => s.local_addr().ok().map(|a| a.port()),
                Some(NetHandle::Udp(s)) => s.local_addr().ok().map(|a| a.port()),
                None => None,
            }
            .unwrap_or(0);
            MirValue::i64(i64::from(port))
        }
        "tcp_close" => {
            let id = net_id(block, need(block, args, 0, name)?)?;
            if let Some(slot) = host.lock().net.get_mut(id) {
                *slot = None;
            }
            MirValue::Unit
        }
        "tcp_set_nonblocking" => {
            let flag = matches!(need(block, args, 1, name)?.peel(), MirValue::Bool(true));
            let stream = clone_stream(host, block, need(block, args, 0, name)?)?;
            stream.set_nonblocking(flag).map_err(|e| trap(block, e))?;
            MirValue::Unit
        }
        "tcp_shutdown_write" => {
            let stream = clone_stream(host, block, need(block, args, 0, name)?)?;
            let _ = stream.shutdown(std::net::Shutdown::Write);
            MirValue::Unit
        }
        "tcp_wait_read" => {
            let wait = as_int(block, need(block, args, 1, name)?)?.max(0) as u64;
            let id = net_id(block, need(block, args, 0, name)?)?;
            let kind = {
                let inner = host.lock();
                match inner.net.get(id).and_then(|h| h.as_ref()) {
                    Some(NetHandle::Listener(_)) => 0,
                    Some(NetHandle::Stream(_)) => 1,
                    Some(NetHandle::Udp(_)) => 2,
                    None => return Err(trap(block, "tcp_wait_read on a closed handle")),
                }
            };
            if kind == 0 {
                // A listener has no portable peek; a later accept blocks until
                // the client connects, which is the same observable order.
                MirValue::Bool(true)
            } else {
                let stream = clone_stream(host, block, need(block, args, 0, name)?)?;
                MirValue::Bool(wait_readable(&stream, wait))
            }
        }
        "tcp_try_recv" => {
            let limit = as_int(block, need(block, args, 1, name)?)? as usize;
            let mut stream = clone_stream(host, block, need(block, args, 0, name)?)?;
            let _ = stream.set_nonblocking(true);
            let mut buf = vec![0u8; limit.max(1)];
            let read = stream.read(&mut buf);
            let _ = stream.set_nonblocking(false);
            match read {
                Ok(n) => wrap_result(
                    body,
                    dest,
                    block,
                    true,
                    MirValue::String(String::from_utf8_lossy(&buf[..n]).into_owned()),
                )?,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String("would block".to_string()),
                )?,
                Err(err) => wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String(err.to_string()),
                )?,
            }
        }
        "tcp_accept_timeout" => {
            let wait = as_int(block, need(block, args, 1, name)?)?.max(0) as u64;
            let id = net_id(block, need(block, args, 0, name)?)?;
            let listener = {
                let inner = host.lock();
                match inner.net.get(id).and_then(|h| h.as_ref()) {
                    Some(NetHandle::Listener(listener)) => {
                        listener.try_clone().map_err(|e| trap(block, e))?
                    }
                    _ => return Err(trap(block, "tcp_accept on a closed handle")),
                }
            };
            let _ = listener.set_nonblocking(true);
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait);
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        break wrap_result(body, dest, block, true, MirValue::i64(push(host, NetHandle::Stream(stream))))?;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline {
                            break wrap_result(
                                body,
                                dest,
                                block,
                                false,
                                MirValue::String("timed out".to_string()),
                            )?;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(err) => return Err(trap(block, err)),
                }
            }
        }
        "tcp_recv_queued" => {
            let stream = clone_stream(host, block, need(block, args, 0, name)?)?;
            let mut buf = [0u8; 1024];
            match stream.peek(&mut buf) {
                Ok(n) => MirValue::i64(n as i64),
                Err(_) => MirValue::i64(0),
            }
        }
        "udp_bind" => {
            let port = as_int(block, need(block, args, 0, name)?)? as u16;
            let sock = UdpSocket::bind(("127.0.0.1", port)).map_err(|e| trap(block, e))?;
            MirValue::i64(push(host, NetHandle::Udp(sock)))
        }
        "udp_port" => {
            let id = net_id(block, need(block, args, 0, name)?)?;
            let port = match host.lock().net.get(id).and_then(|h| h.as_ref()) {
                Some(NetHandle::Udp(s)) => s.local_addr().ok().map(|a| a.port()).unwrap_or(0),
                _ => 0,
            };
            MirValue::i64(i64::from(port))
        }
        "udp_send_to" => {
            let id = net_id(block, need(block, args, 0, name)?)?;
            let addr = resolve_ipv4(block, &as_str(block, need(block, args, 1, name)?)?)?;
            let port = as_int(block, need(block, args, 2, name)?)? as u16;
            let data = as_str(block, need(block, args, 3, name)?)?;
            if data.len() > 65507 {
                return Err(trap(block, "udp_send_to payload limit is 65507 bytes"));
            }
            match host.lock().net.get(id).and_then(|h| h.as_ref()) {
                Some(NetHandle::Udp(sock)) => {
                    let n = sock
                        .send_to(data.as_bytes(), (addr, port))
                        .map_err(|e| trap(block, net_err(&e)))?;
                    MirValue::i64(n as i64)
                }
                _ => return Err(trap(block, "udp_send_to on a closed handle")),
            }
        }
        "udp_recv_from" => {
            let sock = clone_udp(host, block, need(block, args, 0, name)?)?;
            let limit = as_int(block, need(block, args, 1, name)?)? as usize;
            let mut buf = vec![0u8; limit.max(1)];
            let (n, _) = sock.recv_from(&mut buf).map_err(|e| trap(block, e))?;
            MirValue::String(String::from_utf8_lossy(&buf[..n]).into_owned())
        }
        "udp_recv_timeout" => {
            let sock = clone_udp(host, block, need(block, args, 0, name)?)?;
            let limit = as_int(block, need(block, args, 1, name)?)? as usize;
            let wait = as_int(block, need(block, args, 2, name)?)?.max(0) as u64;
            let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(wait.max(1))));
            let mut buf = vec![0u8; limit.max(1)];
            match sock.recv_from(&mut buf) {
                Ok((n, _)) => wrap_result(
                    body,
                    dest,
                    block,
                    true,
                    MirValue::String(String::from_utf8_lossy(&buf[..n]).into_owned()),
                )?,
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        || err.kind() == std::io::ErrorKind::TimedOut =>
                {
                    wrap_result(
                        body,
                        dest,
                        block,
                        false,
                        MirValue::String("timed out".to_string()),
                    )?
                }
                Err(err) => wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String(net_err(&err)),
                )?,
            }
        }
        "tls_connect" | "tls_send" | "tls_recv" | "tls_close" => {
            return Err(MirEvalError::UnsupportedFeature {
                block,
                detail: format!("{name} is not available in the MIR interpreter"),
            });
        }
        _ => return Ok(None),
    }))
}

fn push(host: &mut super::BuiltinHost, handle: NetHandle) -> i64 {
    let mut inner = host.lock();
    inner.net.push(Some(handle));
    inner.net.len() as i64
}

fn net_id(block: BasicBlockId, value: &MirValue) -> Result<usize, MirEvalError> {
    let id = as_int(block, value)?;
    if id < 1 {
        return Err(trap(block, "closed network handle"));
    }
    Ok(id as usize - 1)
}

fn clone_udp(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    value: &MirValue,
) -> Result<UdpSocket, MirEvalError> {
    let id = net_id(block, value)?;
    let inner = host.lock();
    match inner.net.get(id).and_then(|h| h.as_ref()) {
        Some(NetHandle::Udp(sock)) => sock.try_clone().map_err(|e| trap(block, e)),
        _ => Err(trap(block, "udp socket handle is closed")),
    }
}

fn clone_stream(
    host: &super::BuiltinHost,
    block: BasicBlockId,
    value: &MirValue,
) -> Result<TcpStream, MirEvalError> {
    let id = net_id(block, value)?;
    let inner = host.lock();
    match inner.net.get(id).and_then(|h| h.as_ref()) {
        Some(NetHandle::Stream(stream)) => stream.try_clone().map_err(|e| trap(block, e)),
        _ => Err(trap(block, "tcp stream handle is closed")),
    }
}

fn wait_readable(stream: &TcpStream, wait_ms: u64) -> bool {
    let _ = stream.set_nonblocking(true);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms.max(1));
    loop {
        let mut buf = [0u8; 1];
        match stream.peek(&mut buf) {
            Ok(_) => return true,
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut =>
            {
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(_) => return true,
        }
    }
}

fn resolve_ipv4(block: BasicBlockId, host: &str) -> Result<Ipv4Addr, MirEvalError> {
    let host = resolve_host(block, host)?;
    (host.as_str(), 0)
        .to_socket_addrs()
        .map_err(|e| trap(block, e))?
        .find_map(|addr| match addr {
            std::net::SocketAddr::V4(v4) => Some(*v4.ip()),
            std::net::SocketAddr::V6(_) => None,
        })
        .ok_or_else(|| trap(block, format!("cannot resolve host '{host}'")))
}

fn resolve_host(block: BasicBlockId, host: &str) -> Result<String, MirEvalError> {
    if host == "localhost" {
        return Ok("127.0.0.1".to_string());
    }
    let numeric = !host.is_empty()
        && host
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.');
    if numeric {
        let parts: Vec<&str> = host.split('.').collect();
        if parts.len() != 4 {
            return Err(trap(
                block,
                "host must be a dotted-quad IPv4 address or a resolvable name",
            ));
        }
        for part in parts {
            let octet = part.parse::<u32>().unwrap_or(256);
            if octet > 255 {
                return Err(trap(block, "IPv4 octet out of range"));
            }
        }
    }
    Ok(host.to_string())
}

fn net_err(err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::TimedOut
        || err.kind() == std::io::ErrorKind::WouldBlock
        || err.raw_os_error() == Some(10060)
    {
        "timed out".to_string()
    } else {
        err.to_string()
    }
}

fn trap(block: BasicBlockId, err: impl ToString) -> MirEvalError {
    MirEvalError::AssertionFailed {
        block,
        message: err.to_string(),
    }
}
