# HTTP: requests, streams, and WebSockets

The `Http` service supports buffered HTTP requests, streamed responses (including parsed server-sent events), and WebSockets from both Astra and Rust. All calls share a single queue on the World, and Studio's **Network** panel inspects every call.

Requests run only when `Http.HttpEnabled` is enabled on the scene. A game is limited to 500 calls per minute and at most 64 concurrent open WebSockets.

On a client, scripts require the `ClientHttp` capability ([Capabilities](capabilities.md)). Shipped scripts may contact any host; scripts sent by a server are restricted to the hosts listed in **Project Settings → Capabilities → Allowed hosts** (`api.example.com` or `*.example.com` for subdomains). The transport enforces this allowlist across DNS lookups and redirects, preventing a server from directing clients to unlisted hosts. Rust game code is not checked against client capabilities. Servers and offline games follow the server `EgressPolicy` described below.

## Astra

```luau
local Http = game:GetService("Http")

-- Buffered request. Timeout (seconds) and Retries are optional.
local reply = Http:Request({
    Url = "https://api.example.com/scores",
    Method = "POST",
    Headers = { ["Authorization"] = "Bearer " .. token },
    Body = Http:JSONEncode({ score = 42 }),
    Timeout = 5,
    Retries = 2,
})
print(reply.StatusCode, reply.Body)

-- Cancel an in-flight request by canceling the waiting thread.
local waiting = task.spawn(function() Http:Request({ Url = slowUrl }) end)
task.cancel(waiting)

-- Streamed response: delivers chunks as they arrive and parses SSE.
local feed = Http:Stream({ Url = "https://api.example.com/live" })
feed.Opened:Connect(function(head) print(head.StatusCode) end)
feed.Received:Connect(function(text) end)              -- raw chunk
feed.ServerEvent:Connect(function(event)               -- text/event-stream
    print(event.Event, event.Data, event.Id)
end)
feed.Finished:Connect(function(ok, err) end)
feed:Cancel()

-- WebSocket: accepts a URL string or { Url, Headers, Protocols }.
local socket = Http:WebSocket({ Url = "wss://chat.example.com/room", Protocols = { "chat" } })
socket.Opened:Connect(function(protocol) socket:Send("hello") end)
socket.MessageReceived:Connect(function(text, binary) end)
socket.Closed:Connect(function(code, reason) end)
socket:Close(1000, "bye")
```

`HttpStream.Status` and `WebSocket.Status` report the current state: `Connecting`, `Open`, `Closing`, `Finished`, `Failed`, or `Cancelled`.

## Rust

```rust
use asterune::prelude::*;

fn ask(mut scene: WorldEdit) -> Result {
    let mut http = scene.http()?;
    http.request(HttpRequest::post("https://api.example.com/scores", r#"{"score":42}"#)
        .header("Authorization", "Bearer …")
        .timeout(5.0)
        .retries(2))?;
    let feed = http.stream(HttpRequest::get("https://api.example.com/live"))?;
    let chat = http.web_socket(WebSocketRequest::new("wss://chat.example.com/room").protocol("chat"))?;
    http.send(chat, "hello")?;
    Ok(())
}

fn handle_events(results: Events<HttpResult>, feed: Events<HttpStreamEvent>, chat: Events<WebSocketEvent>) {
    for result in &results {
        if let Ok(response) = &result.result { /* response.status_code, response.body */ }
    }
    for event in &feed {
        match &event.kind {
            HttpStreamEventKind::ServerEvent(sse) => { /* sse.event, sse.data */ }
            HttpStreamEventKind::Finished(result) => {}
            _ => {}
        }
    }
    for event in &chat {
        if let WebSocketEventKind::Message(message) = &event.kind { /* message.text() */ }
    }
}
```

`http.cancel(id)` aborts any pending call (a request completes with an error, a stream finishes with an error, and a WebSocket closes). `http.close(socket, 1000, "bye")` closes a WebSocket with the given code and reason. `scene.read().http_service()?.call(id)` returns the status of a call.

## Transport behavior

Clients, offline games, and servers share the same HTTP transport rules:

- **Concurrency**: Up to 16 active requests and streams total, with at most 6 per host. Additional calls queue in FIFO order.
- **Timeouts and body limits**: Defaults to 30 seconds unless a per-request timeout is set (for streams, the timeout applies until response headers arrive). Buffered response bodies are capped at 4 MB; streams have no size limit.
- **Retries**: Automatic retries apply only to idempotent methods (`GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS`) on connection failures, timeouts, or HTTP 429, 502, 503, and 504 responses. Backoff starts at 0.5 seconds and doubles up to 8 seconds, or honors `Retry-After`.
- **Cancellation**: Canceling a call aborts it immediately whether queued or in flight. Changing scenes cancels all active calls and drops any late responses so nothing reaches the next World.
- **Egress policy (`EgressPolicy`)**: Servers can contact public hosts only unless configured with `allow_private_networks` or `allowed_hosts`. Clients and offline games normally allow requests to any host. Server-sent client scripts can reach only the game's allowed hosts. [Untrusted Studio playtests](capabilities.md#project-trust) also block private network addresses. Checks run at DNS resolution, on IP literals, and on every redirect.

## Network panel

During Studio playtests, every running process reports its HTTP calls to the **Network** panel (**Test → Profile → Network**). Each entry displays method, URL, status, timing, size, headers, request and response body previews (up to 64 KB), and streamed or WebSocket messages. Filter entries by URL, method, or status, or click **Clear** to reset the list. The panel clears automatically at the start of each run.
