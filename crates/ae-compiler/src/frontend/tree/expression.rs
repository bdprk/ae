use super::*;

impl<'a> TreePrinter<'a> {
    pub(super) fn expression_text(&mut self, expr: &Expr) -> String {
        let mut text = String::new();
        self.expression(expr, &mut text);
        text
    }

    pub(super) fn expression(&mut self, expr: &Expr, out: &mut String) {
        match expr {
            Expr::Number(n) => out.push_str(&n.to_string()),
            Expr::FloatLit(x) => out.push_str(&x.to_string()),
            Expr::BoolLit(b) => out.push_str(if *b { "true" } else { "false" }),
            Expr::CharLit(c) => out.push_str(&format!("{c:?}")),
            Expr::Unit => out.push_str("()"),
            Expr::StrLit(text, line, col) => {
                out.push_str(&format!("{:?} @ {}:{}", text, line, col))
            }
            Expr::Variable(id, ty, line, col) => out.push_str(&format!(
                "v{} ({}) @ {}:{}",
                id,
                ty.name(self.ctx),
                line,
                col
            )),
            Expr::Field(base, fname, fty) => {
                self.expression(base, out);
                out.push_str(&format!(".{} ({})", fname, fty.name(self.ctx)));
            }
            Expr::Call(id, args, ret, _, _) => {
                out.push_str(&format!("fn#{}(", id));
                self.arguments(args, out);
                out.push_str(&format!(") -> {}", ret.name(self.ctx)));
            }
            Expr::FnCall(id, args, ret, _) => {
                out.push_str(&format!("v{}(", id));
                self.arguments(args, out);
                out.push_str(&format!(") -> {}", ret.name(self.ctx)));
            }
            Expr::FnExprCall(callee, args, ret, _) => {
                out.push_str(&format!("({})(", self.expression_text(callee)));
                self.arguments(args, out);
                out.push_str(&format!(") -> {}", ret.name(self.ctx)));
            }
            // M2.12 slice 2: the raw-pointer shapes.
            Expr::BorrowAs(operand, ..) => {
                out.push('&');
                out.push_str(&self.expression_text(operand));
            }
            Expr::DerefPtr(pointer, _, _) => {
                out.push('*');
                out.push_str(&self.expression_text(pointer));
            }
            Expr::PtrCast(operand, mutable, pointee_id, _, _) => {
                out.push('(');
                out.push_str(if *mutable { "*mut " } else { "*const " });
                out.push_str(&self.ctx.ptr_pointee(*pointee_id).name(self.ctx));
                out.push_str(")(");
                out.push_str(&self.expression_text(operand));
                out.push(')');
            }
            Expr::PtrWrite(pointer, value, _, _, _) => {
                out.push_str("ptr_write(");
                out.push_str(&self.expression_text(pointer));
                out.push_str(", ");
                out.push_str(&self.expression_text(value));
                out.push(')');
            }
            Expr::PtrDropInPlace(pointer, _, _, _) => {
                out.push_str("ptr_drop_in_place(");
                out.push_str(&self.expression_text(pointer));
                out.push(')');
            }
            Expr::PtrOffset(pointer, count, bytewise, _, _) => {
                let name = if *bytewise { "byte_offset" } else { "offset" };
                out.push_str(name);
                out.push('(');
                out.push_str(&self.expression_text(pointer));
                out.push_str(", ");
                out.push_str(&self.expression_text(count));
                out.push(')');
            }
            Expr::ClosureLit(cid) => out.push_str(&format!("closure#{}", cid)),
            Expr::FnRef(fn_id, _) => out.push_str(&format!("fn#{}", fn_id)),
            Expr::AtomicNew(value) => {
                out.push_str(&format!("cell_new({})", self.expression_text(value)))
            }
            Expr::AtomicLoad(handle) => {
                out.push_str(&format!("cell_load({})", self.expression_text(handle)))
            }
            Expr::SharedNew(value, _) => {
                out.push_str(&format!("shared_new({})", self.expression_text(value)))
            }
            Expr::SharedGet(handle, _) => {
                out.push_str(&format!("shared_get({})", self.expression_text(handle)))
            }
            Expr::MutexNew => out.push_str("mutex_new()"),
            Expr::MutexLock(handle) => {
                out.push_str(&format!("mutex_lock({})", self.expression_text(handle)))
            }
            Expr::ChanNew(cap) => out.push_str(&format!("chan_new({})", self.expression_text(cap))),
            Expr::ChanSend(ch, val) => out.push_str(&format!(
                "chan_send({}, {})",
                self.expression_text(ch),
                self.expression_text(val)
            )),
            Expr::ChanTrySend(ch, val) => out.push_str(&format!(
                "chan_try_send({}, {})",
                self.expression_text(ch),
                self.expression_text(val)
            )),
            Expr::ChanRecv(ch) => out.push_str(&format!("chan_recv({})", self.expression_text(ch))),
            Expr::ChanSelect(c1, c2) => out.push_str(&format!(
                "chan_select({}, {})",
                self.expression_text(c1),
                self.expression_text(c2)
            )),
            Expr::ExecNew => out.push_str("exec_new()"),
            Expr::ExecRun(ex) => out.push_str(&format!("exec_run({})", self.expression_text(ex))),
            Expr::ScopeNew => out.push_str("scope_new()"),
            Expr::PoolNew(n) => out.push_str(&format!("pool_new({})", self.expression_text(n))),
            Expr::PoolJoin(p) => out.push_str(&format!("pool_join({})", self.expression_text(p))),
            Expr::AtomicAdd(handle, value) => out.push_str(&format!(
                "cell_add({}, {})",
                self.expression_text(handle),
                self.expression_text(value)
            )),
            Expr::AtomicCas(handle, expect, new) => out.push_str(&format!(
                "cell_cas({}, {}, {})",
                self.expression_text(handle),
                self.expression_text(expect),
                self.expression_text(new)
            )),
            // The handle and the capture slots print like any expression; the
            // shape mirrors the surface form the programmer wrote.
            Expr::Spawn(slots, callable, ..) => {
                out.push_str("spawn(");
                self.expression(callable, out);
                for slot in slots {
                    out.push_str(", ");
                    self.expression(slot, out);
                }
                out.push(')');
            }
            Expr::Wait(handle, ..) => {
                out.push_str("wait(");
                self.expression(handle, out);
                out.push(')');
            }
            Expr::Binary(a, op, b, line, col, ty) => {
                self.expression(a, out);
                out.push_str(&format!(" {} ", operator_text(op)));
                self.expression(b, out);
                out.push_str(&format!(" ({} @ {}:{})", ty.name(self.ctx), line, col));
            }
            Expr::Neg(a, line, col) => {
                out.push('-');
                self.expression(a, out);
                out.push_str(&format!(" @ {}:{}", line, col));
            }
            Expr::Not(a) => {
                out.push('!');
                self.expression(a, out);
            }
            Expr::StrEq(a, b, negated) => {
                self.expression(a, out);
                out.push_str(if *negated { " !=s " } else { " ==s " });
                self.expression(b, out);
            }
            Expr::Len(a, line, col) => {
                out.push_str("len(");
                self.expression(a, out);
                out.push_str(&format!(") @ {}:{}", line, col));
            }
            Expr::StructLit(sid, values) => {
                out.push_str(&format!("struct #{} {{ ", sid));
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    self.expression(value, out);
                }
                out.push_str(" }");
            }
            Expr::EnumLit(name, eid, vidx, values) => {
                out.push_str(&format!("{}#{}::variant#{}(", name, eid, vidx));
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    self.expression(value, out);
                }
                out.push(')');
            }
            Expr::VecLit(values, ty, line, col) => {
                out.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    self.expression(value, out);
                }
                out.push_str(&format!("] ({}) @ {}:{}", ty.name(self.ctx), line, col));
            }
            Expr::Index(id, len, index, line, col, _) => {
                out.push_str(&format!("v{}[", id));
                self.expression(index, out);
                out.push_str(&format!("] (len {} @ {}:{})", len, line, col));
            }
            Expr::VecIndex(id, index, line, col, borrowed, elem) => {
                out.push_str(&format!("v{}{}[", id, if *borrowed { "&" } else { "" }));
                self.expression(index, out);
                out.push_str(&format!("] ({}) @ {}:{}", elem.name(self.ctx), line, col));
            }
            Expr::VecIndexOf(base, index, line, col, elem) => {
                self.expression(base, out);
                out.push('[');
                self.expression(index, out);
                out.push_str(&format!("] ({}) @ {}:{}", elem.name(self.ctx), line, col));
            }
            Expr::StrVecIndex(id, index, line, col, borrowed) => {
                out.push_str(&format!("v{}{}[", id, if *borrowed { "&" } else { "" }));
                self.expression(index, out);
                out.push_str(&format!("] (view) @ {}:{}", line, col));
            }
            Expr::SliceView(id, field, start, end, line, col) => {
                out.push_str(&format!("slice_view(v{}", id));
                if let Some(fname) = field {
                    out.push_str(&format!(".{}", fname));
                }
                out.push_str(", ");
                self.expression(start, out);
                out.push_str(", ");
                self.expression(end, out);
                out.push_str(&format!(") @ {}:{}", line, col));
            }
            Expr::Tokens(id, field, sep, line, col) => {
                out.push_str(&format!("tokens(v{}", id));
                if let Some(fname) = field {
                    out.push_str(&format!(".{}", fname));
                }
                out.push_str(", ");
                self.expression(sep, out);
                out.push_str(&format!(") @ {}:{}", line, col));
            }
            Expr::MapNew(line, col, kind) => {
                out.push_str(&format!("map_new({}) @ {}:{}", kind.label(), line, col))
            }
            Expr::MapGet(place, key, ret, line, col) => {
                out.push_str(&format!("map_get({}, ", self.map_place_text(place)));
                self.expression(key, out);
                out.push_str(&format!(") -> {} @ {}:{}", ret.name(self.ctx), line, col));
            }
            Expr::MapHas(place, key, line, col) | Expr::MapRemove(place, key, line, col) => {
                out.push_str(if matches!(expr, Expr::MapHas(..)) {
                    "map_has("
                } else {
                    "map_remove("
                });
                out.push_str(&self.map_place_text(place));
                out.push_str(", ");
                self.expression(key, out);
                out.push_str(&format!(") @ {}:{}", line, col));
            }
            Expr::MapInc(place, key, delta, line, col) => {
                out.push_str(&format!("map_inc({}, ", self.map_place_text(place)));
                self.expression(key, out);
                out.push_str(", ");
                self.expression(delta, out);
                out.push_str(&format!(") @ {}:{}", line, col));
            }
            Expr::MapKeys(place, line, col) => out.push_str(&format!(
                "keys({}) @ {}:{}",
                self.map_place_text(place),
                line,
                col
            )),
            Expr::MapValues(place, line, col) => out.push_str(&format!(
                "values({}) @ {}:{}",
                self.map_place_text(place),
                line,
                col
            )),
            Expr::TcpListen(port, line, col) => {
                self.expression(port, out);
                out.push_str(&format!(" tcp_listen @ {}:{}", line, col));
            }
            Expr::TcpAccept(handle, line, col) => {
                self.expression(handle, out);
                out.push_str(&format!(" tcp_accept @ {}:{}", line, col));
            }
            Expr::TcpConnect(host, port, line, col) => {
                self.expression(host, out);
                out.push(' ');
                self.expression(port, out);
                out.push_str(&format!(" tcp_connect @ {}:{}", line, col));
            }
            Expr::TcpSend(handle, data, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(data, out);
                out.push_str(&format!(" tcp_send @ {}:{}", line, col));
            }
            Expr::TlsConnect(host, port, line, col) => {
                self.expression(host, out);
                out.push(' ');
                self.expression(port, out);
                out.push_str(&format!(" tls_connect @ {}:{}", line, col));
            }
            Expr::TlsSend(handle, data, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(data, out);
                out.push_str(&format!(" tls_send @ {}:{}", line, col));
            }
            Expr::TlsRecv(handle, limit, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(limit, out);
                out.push_str(&format!(" tls_recv @ {}:{}", line, col));
            }
            Expr::TcpRecv(handle, limit, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(limit, out);
                out.push_str(&format!(" tcp_recv @ {}:{}", line, col));
            }
            Expr::TcpRecvExact(handle, limit, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(limit, out);
                out.push_str(&format!(" tcp_recv_exact @ {}:{}", line, col));
            }
            Expr::TcpRecvTimeout(handle, limit, wait, _, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(limit, out);
                out.push(' ');
                self.expression(wait, out);
                out.push_str(&format!(" tcp_recv_timeout @ {}:{}", line, col));
            }
            Expr::TcpAcceptTimeout(handle, wait, _, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(wait, out);
                out.push_str(&format!(" tcp_accept_timeout @ {}:{}", line, col));
            }
            Expr::TcpSetNonblocking(handle, on, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(on, out);
                out.push_str(&format!(" tcp_set_nonblocking @ {}:{}", line, col));
            }
            Expr::TcpWaitRead(handle, wait, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(wait, out);
                out.push_str(&format!(" tcp_wait_read @ {}:{}", line, col));
            }
            Expr::TcpTryRecv(handle, limit, _, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(limit, out);
                out.push_str(&format!(" tcp_try_recv @ {}:{}", line, col));
            }
            Expr::TcpShutdownWrite(handle, line, col) => {
                self.expression(handle, out);
                out.push_str(&format!(" tcp_shutdown_write @ {}:{}", line, col));
            }
            Expr::UdpBind(port, line, col) => {
                self.expression(port, out);
                out.push_str(&format!(" udp_bind @ {}:{}", line, col));
            }
            Expr::UdpPort(handle, line, col) => {
                self.expression(handle, out);
                out.push_str(&format!(" udp_port @ {}:{}", line, col));
            }
            Expr::UdpSendTo(handle, host, port, text, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(host, out);
                out.push(' ');
                self.expression(port, out);
                out.push(' ');
                self.expression(text, out);
                out.push_str(&format!(" udp_send_to @ {}:{}", line, col));
            }
            Expr::UdpRecvFrom(handle, limit, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(limit, out);
                out.push_str(&format!(" udp_recv_from @ {}:{}", line, col));
            }
            Expr::UdpRecvTimeout(handle, limit, wait, _, line, col) => {
                self.expression(handle, out);
                out.push(' ');
                self.expression(limit, out);
                out.push(' ');
                self.expression(wait, out);
                out.push_str(&format!(" udp_recv_timeout @ {}:{}", line, col));
            }
            Expr::TcpClose(handle, line, col) => {
                self.expression(handle, out);
                out.push_str(&format!(" tcp_close @ {}:{}", line, col));
            }
            Expr::TlsClose(handle, line, col) => {
                self.expression(handle, out);
                out.push_str(&format!(" tls_close @ {}:{}", line, col));
            }
            Expr::TcpPort(handle, line, col) => {
                self.expression(handle, out);
                out.push_str(&format!(" tcp_port @ {}:{}", line, col));
            }
            Expr::TcpRecvQueued(handle, line, col) => {
                self.expression(handle, out);
                out.push_str(&format!(" tcp_recv_queued @ {}:{}", line, col));
            }
            Expr::MathCall(index, args, line, col) => {
                let (name, _, _) = MATH_FNS[*index as usize];
                out.push_str(&format!("{}(", name));
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    self.expression(arg, out);
                }
                out.push_str(&format!(") @ {}:{}", line, col));
            }
            Expr::IntMathCall(kind, a, b, line, col) => {
                out.push_str(kind.name());
                out.push('(');
                self.expression(a, out);
                if let Some(b) = b {
                    out.push_str(", ");
                    self.expression(b, out);
                }
                out.push_str(&format!(") @ {}:{}", line, col));
            }
            Expr::IntMethod(kind, recv, arg, ty, line, col) => {
                out.push_str(&format!("{}(", kind.mir_name()));
                self.expression(recv, out);
                if let Some(arg) = arg {
                    out.push_str(", ");
                    self.expression(arg, out);
                }
                out.push_str(&format!(") -> {} @ {}:{}", ty.name(self.ctx), line, col));
            }
            other => out.push_str(&format!("<expr {:?}>", std::mem::discriminant(other))),
        }
    }

    fn arguments(&mut self, args: &[Argument], out: &mut String) {
        for (index, arg) in args.iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            match arg {
                Argument::Value(e) => self.expression(e, out),
                Argument::View(e) => {
                    out.push_str("view ");
                    self.expression(e, out);
                }
                Argument::Borrow(id, takes_address) => {
                    out.push_str(&format!("{}v{}", if *takes_address { "&" } else { "" }, id))
                }
                Argument::FnPtr(id, _) => out.push_str(&format!("fnptr#{id}")),
            }
        }
    }
}
