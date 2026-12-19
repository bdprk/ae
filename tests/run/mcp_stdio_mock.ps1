# Scripted MCP stdio server for the tests/run/mcp_stdio_agent.ae fixture.
while ($true) {
    $line = [Console]::In.ReadLine()
    if ($null -eq $line) { break }
    if ($line.Trim().Length -eq 0) { continue }
    $msg = $line | ConvertFrom-Json
    if ($null -eq $msg.id) { continue }
    $id = $msg.id
    if ($msg.method -eq 'initialize') {
        $resp = '{"jsonrpc":"2.0","id":' + $id + ',"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"mock","version":"0.1"}}}'
    } elseif ($msg.method -eq 'tools/list') {
        $resp = '{"jsonrpc":"2.0","id":' + $id + ',"result":{"tools":[{"name":"echo","description":"Echo the message","inputSchema":{"type":"object","properties":{"message":{"type":"string"}},"required":["message"]}},{"name":"fail","description":"Always fails","inputSchema":{"type":"object","properties":{}}}]}}'
    } elseif ($msg.method -eq 'tools/call') {
        if ($msg.params.name -eq 'echo') {
            $resp = '{"jsonrpc":"2.0","id":' + $id + ',"result":{"content":[{"type":"text","text":"echo:hi"}]}}'
        } elseif ($msg.params.name -eq 'fail') {
            $resp = '{"jsonrpc":"2.0","id":' + $id + ',"result":{"content":[{"type":"text","text":"boom"}],"isError":true}}'
        } elseif ($msg.params.name -eq 'slow') {
            $resp = ''
        } else {
            $resp = '{"jsonrpc":"2.0","id":' + $id + ',"error":{"code":-32602,"message":"unknown tool"}}'
        }
    } else {
        $resp = '{"jsonrpc":"2.0","id":' + $id + ',"error":{"code":-32601,"message":"unknown method"}}'
    }
    if ($resp.Length -gt 0) {
        [Console]::Out.WriteLine($resp)
        [Console]::Out.Flush()
    }
}
