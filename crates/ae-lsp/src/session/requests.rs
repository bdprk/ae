use super::*;

impl LspSession {
    /// Dispatch a JSON-RPC 2.0 `textDocument/hover` request and return a JSON-RPC response.
    pub fn handle_hover_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(request, "textDocument/hover", cancel, Self::hover_json)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/definition` request and return a JSON-RPC response.
    pub fn handle_definition_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/definition",
            cancel,
            Self::definition_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/references` request and return a JSON-RPC response.
    pub fn handle_references_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let (id, uri, position) =
            match validate_position_request(request, "textDocument/references") {
                Ok(parts) => parts,
                Err(err_resp) => return err_resp,
            };
        let include_declaration = extract_include_declaration(request);
        let result = self.references_json(uri, position, include_declaration, cancel);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/completion` request and return a JSON-RPC response.
    pub fn handle_completion_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/completion",
            cancel,
            Self::completion_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/prepareRename` request and return a JSON-RPC response.
    pub fn handle_prepare_rename_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/prepareRename",
            cancel,
            Self::prepare_rename_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/rename` request and return a JSON-RPC response.
    pub fn handle_rename_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let (id, uri, position) = match validate_position_request(request, "textDocument/rename") {
            Ok(parts) => parts,
            Err(err_resp) => return err_resp,
        };
        let Some(new_name) = extract_new_name(request) else {
            return json_rpc_error(id, -32602, "missing or invalid params.newName");
        };
        let result = self.rename_json(uri, position, new_name, cancel);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `workspace/symbol` request and return a JSON-RPC response.
    pub fn handle_workspace_symbol_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let Some(method) = request.get("method").and_then(JsonValue::as_str) else {
            return json_rpc_error(id, -32600, "missing JSON-RPC method");
        };
        if method != "workspace/symbol" {
            return json_rpc_error(id, -32601, format!("method not found: {method}"));
        }
        let query = match extract_workspace_query(request) {
            Ok(q) => q,
            Err(msg) => return json_rpc_error(id, -32602, msg),
        };
        let result = self.workspace_symbols_json(query, cancel);
        dispatch_session_result(id, result)
    }

    /// Compute LSP `SignatureHelp` JSON for `uri` at UTF-16 `position`, or `JsonValue::Null`.
    pub fn signature_help_json(
        &mut self,
        uri: &str,
        position: Position,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        let (text, line_index, parsed) = self.parse_open_document(uri, cancel)?;
        Ok(signature_help_at_position(
            &text,
            &line_index,
            &parsed.declarations,
            position,
        ))
    }

    /// Compute LSP `CodeAction[]` JSON for `uri`.
    pub fn code_action_json(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        check_cancel(cancel)?;
        let doc = self
            .documents
            .get(uri)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;
        Ok(code_actions_for_document(uri, &doc.text, &doc.line_index))
    }

    /// Compute LSP `TextEdit[]` JSON for `textDocument/formatting`.
    pub fn formatting_json(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<JsonValue, SessionError> {
        check_cancel(cancel)?;
        let doc = self
            .documents
            .get(uri)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;
        Ok(formatting_edits_json(&doc.text, &doc.line_index))
    }

    /// Dispatch a JSON-RPC 2.0 `initialize` request and return a JSON-RPC response.
    pub fn handle_initialize_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let result = check_cancel(cancel).map(|()| initialize_result_json());
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `shutdown` request and return a JSON-RPC response.
    pub fn handle_shutdown_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let result = check_cancel(cancel).map(|()| JsonValue::Null);
        dispatch_session_result(id, result)
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/signatureHelp` request and return a JSON-RPC response.
    pub fn handle_signature_help_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_position_request(
            request,
            "textDocument/signatureHelp",
            cancel,
            Self::signature_help_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/codeAction` request and return a JSON-RPC response.
    pub fn handle_code_action_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_uri_request(
            request,
            "textDocument/codeAction",
            cancel,
            Self::code_action_json,
        )
    }

    /// Dispatch a JSON-RPC 2.0 `textDocument/formatting` request and return a JSON-RPC response.
    pub fn handle_formatting_request(
        &mut self,
        request: &JsonValue,
        cancel: &CancelToken,
    ) -> JsonValue {
        self.dispatch_uri_request(
            request,
            "textDocument/formatting",
            cancel,
            Self::formatting_json,
        )
    }

    pub(super) fn dispatch_uri_request(
        &mut self,
        request: &JsonValue,
        expected_method: &str,
        cancel: &CancelToken,
        f: fn(&mut Self, &str, &CancelToken) -> Result<JsonValue, SessionError>,
    ) -> JsonValue {
        let (id, uri) = match validate_uri_request(request, expected_method) {
            Ok(parts) => parts,
            Err(err_resp) => return err_resp,
        };
        let result = f(self, uri, cancel);
        dispatch_session_result(id, result)
    }

    pub(super) fn dispatch_position_request(
        &mut self,
        request: &JsonValue,
        expected_method: &str,
        cancel: &CancelToken,
        f: fn(&mut Self, &str, Position, &CancelToken) -> Result<JsonValue, SessionError>,
    ) -> JsonValue {
        let (id, uri, position) = match validate_position_request(request, expected_method) {
            Ok(parts) => parts,
            Err(err_resp) => return err_resp,
        };
        let result = f(self, uri, position, cancel);
        dispatch_session_result(id, result)
    }

    /// Unified JSON-RPC 2.0 request router for supported LSP methods.
    pub fn handle_request(&mut self, request: &JsonValue, cancel: &CancelToken) -> JsonValue {
        let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
        let Some(method) = request.get("method").and_then(JsonValue::as_str) else {
            return json_rpc_error(id, -32600, "missing JSON-RPC method");
        };
        match method {
            "initialize" => self.handle_initialize_request(request, cancel),
            "shutdown" => self.handle_shutdown_request(request, cancel),
            "textDocument/documentSymbol" => self.handle_document_symbol_request(request, cancel),
            "textDocument/hover" => self.handle_hover_request(request, cancel),
            "textDocument/definition" => self.handle_definition_request(request, cancel),
            "textDocument/references" => self.handle_references_request(request, cancel),
            "textDocument/completion" => self.handle_completion_request(request, cancel),
            "textDocument/signatureHelp" => self.handle_signature_help_request(request, cancel),
            "textDocument/codeAction" => self.handle_code_action_request(request, cancel),
            "textDocument/prepareRename" => self.handle_prepare_rename_request(request, cancel),
            "textDocument/rename" => self.handle_rename_request(request, cancel),
            "textDocument/formatting" => self.handle_formatting_request(request, cancel),
            "workspace/symbol" => self.handle_workspace_symbol_request(request, cancel),
            _ => json_rpc_error(id, -32601, format!("method not found: {method}")),
        }
    }

    pub(super) fn parse_open_document(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<(String, LineIndex, ae_query::ParseSummary), SessionError> {
        check_cancel(cancel)?;
        let (file_id, text, line_index) = {
            let doc = self
                .documents
                .get(uri)
                .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;
            (doc.file_id, doc.text.clone(), doc.line_index.clone())
        };
        check_cancel(cancel)?;
        let parsed = self.db.parse_file(file_id)?;
        check_cancel(cancel)?;
        Ok((text, line_index, parsed))
    }

    /// Compute and record the public-interface [`Fingerprint`] for `uri`.
    pub fn interface_fingerprint(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<Fingerprint, SessionError> {
        check_cancel(cancel)?;

        let file_id = self
            .documents
            .get(uri)
            .map(|d| d.file_id)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;

        check_cancel(cancel)?;
        let fp = self.db.public_interface_fingerprint(file_id)?;

        check_cancel(cancel)?;
        if let Some(doc) = self.documents.get_mut(uri) {
            doc.last_interface_fingerprint = Some(fp);
        }

        Ok(fp)
    }

    /// Run [`QueryDb::check_file`] for `uri`, respecting `cancel` and early cutoff.
    pub fn check_with_cancel(
        &mut self,
        uri: &str,
        cancel: &CancelToken,
    ) -> Result<CheckSummary, SessionError> {
        check_cancel(cancel)?;

        let file_id = self
            .documents
            .get(uri)
            .map(|d| d.file_id)
            .ok_or_else(|| SessionError::UnknownDocument(uri.to_owned()))?;

        check_cancel(cancel)?;
        let summary = self.db.check_file(file_id)?;

        check_cancel(cancel)?;
        Ok(summary)
    }
}
