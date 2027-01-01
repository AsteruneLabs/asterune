#!/usr/bin/env python3
"""Exercise the real stdio -> socket -> open Studio -> engine workflow.

Nothing here configures the two halves: Studio is opened with no MCP flags and
the client is started with no port and no token, exactly as an installed MCP
client would start it. The session directory and the preferences file are pinned
into a temporary directory so the run cannot see, or disturb, a Studio the
developer has open.

Requires a built asterune-studio executable, a display and a graphics adapter.
Creates/removes its own temporary project. Optionally retains a preview PNG.
"""
import argparse
import base64
import json
from pathlib import Path
import os
import queue
import signal
import socket
import struct
import subprocess
import tempfile
import threading
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--preview", type=Path)
    args = parser.parse_args()
    binary = str(args.binary.resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="asterune-mcp-smoke-") as directory:
        root = Path(directory)
        sessions = root / "sessions"
        env = dict(
            os.environ,
            ASTERUNE_STUDIO_MCP_DIR=str(sessions),
            ASTERUNE_STUDIO_SETTINGS_PATH=str(root / "studio.json"),
        )
        project = root / "game"
        subprocess.run([binary, "new", str(project), "MCP smoke"], env=env, check=True, capture_output=True)
        with (root / "studio.log").open("w+") as log:
            studio = subprocess.Popen([binary, "open", str(project)], env=env, stdout=log, stderr=log, start_new_session=(os.name == "posix"))
            client = None
            try:
                deadline = time.monotonic() + 25
                while True:
                    if studio.poll() is not None:
                        raise RuntimeError("Studio exited before opening the bridge")
                    published = sorted(sessions.glob("*.json")) if sessions.exists() else []
                    if published:
                        session = json.loads(published[0].read_text())
                        assert session["project"] == "MCP smoke", session
                        assert session["port"] > 0 and len(session["token"]) >= 32, session
                        try:
                            with socket.create_connection(("127.0.0.1", session["port"]), timeout=.2):
                                break
                        except OSError:
                            pass
                    if time.monotonic() >= deadline:
                        raise TimeoutError("Studio did not announce a bridge")
                    time.sleep(.1)
                client = subprocess.Popen([binary, "mcp"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True, bufsize=1)
                incoming = queue.Queue()

                def read_output():
                    for line in client.stdout:
                        incoming.put(line)
                    incoming.put(None)

                threading.Thread(target=read_output, daemon=True).start()
                sequence = 0

                def rpc(method, params, notification=False):
                    nonlocal sequence
                    sequence += 1
                    message = {"jsonrpc": "2.0", "method": method, "params": params}
                    if not notification:
                        message["id"] = sequence
                    client.stdin.write(json.dumps(message) + "\n")
                    client.stdin.flush()
                    if notification:
                        return None
                    line = incoming.get(timeout=40)
                    assert line is not None, "stdio server exited"
                    response = json.loads(line)
                    assert response["id"] == sequence, response
                    assert "error" not in response, response
                    return response["result"]

                def tool(name, **arguments):
                    result = rpc("tools/call", {"name": name, "arguments": arguments})
                    assert not result.get("isError"), result
                    if result["content"][0]["type"] == "image":
                        return result["content"][0]
                    return json.loads(result["content"][0]["text"])

                assert rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "studio-smoke", "version": "1"}})["serverInfo"]["name"] == "asterune-studio"
                rpc("notifications/initialized", {}, notification=True)
                advertised = rpc("tools/list", {})["tools"]
                names = [entry["name"] for entry in advertised]
                assert len(names) == len(set(names)), names
                required = {
                    "get_scene", "execute_astra", "select_instances", "render_scene",
                    "undo", "redo", "edit_scene", "analyze_script", "playtest",
                    "get_console", "save_project",
                }
                assert required <= set(names), f"missing smoke workflow tools: {required - set(names)}"
                assert rpc("resources/read", {"uri": "asterune://studio/guide"})["contents"]
                assert tool("get_scene")["project"] == "MCP smoke"
                tool("execute_astra", label="Build staircase", code="""
local model = Instance.new('Object'); model.Name = 'McpStairs'; model.Parent = world
for i=1,12 do
 Object.block({ Name = 'McpStep'..i, Physics = 'Static', Size = Vector3.new(8,1,2),
  Position = Vector3.new(0,i-.5,i*2), Color = Color.fromRGB(130,155,180), Parent = model })
end
print('built twelve steps')
""")
                scene = tool("get_scene", query="McpStep")
                assert scene["total"] == 12, scene
                model = tool("get_scene", query="McpStairs")["instances"][0]["id"]
                tool("select_instances", ids=[model])
                assert tool("get_scene")["selection"] == [model]
                image = tool("render_scene", ids=[model], width=640, height=480)
                png = base64.b64decode(image["data"])
                assert png[:8] == b"\x89PNG\r\n\x1a\n"
                assert struct.unpack(">II", png[16:24]) == (640, 480)
                if args.preview:
                    args.preview.resolve().write_bytes(png)
                tool("undo")
                assert tool("get_scene", query="McpStep")["total"] == 0
                tool("redo")
                assert tool("get_scene", query="McpStep")["total"] == 12
                tool("edit_scene", label="Gameplay", operations=[{"op": "create", "class": "Script", "name": "McpGameplay", "properties": {"Source": "print('MCP_SMOKE_PLAYTEST_READY')"}}])
                assert tool("analyze_script", source="print('ready')") == []
                assert tool("playtest", action="start")["running"]
                deadline = time.monotonic() + 25
                while True:
                    console = tool("get_console")
                    if any("MCP_SMOKE_PLAYTEST_READY" in entry.get("text", "") for entry in console["entries"]):
                        break
                    if time.monotonic() >= deadline:
                        raise AssertionError(f"playtest did not execute authored gameplay: {console}")
                    time.sleep(.2)
                assert not tool("playtest", action="stop")["running"]
                assert tool("save_project")["saved"]
                assert not tool("get_scene")["dirty"]
                subprocess.run([binary, "inspect", str(project)], check=True, capture_output=True, env=env)
                status = subprocess.run([binary, "mcp", "status"], check=True, capture_output=True, text=True, env=env).stdout
                assert "MCP smoke" in status, status
                snippet = json.loads(subprocess.run([binary, "mcp", "config"], check=True, capture_output=True, text=True, env=env).stdout)
                assert snippet["mcpServers"]["asterune-studio"] == {"command": binary, "args": ["mcp"]}, snippet
                print("PASS: zero-configuration discovery, real Studio stdio/socket integration, 12-part Astra construction, selection, PNG, undo/redo, gameplay playtest/output, save/reopen")
            except BaseException:
                log.flush()
                log.seek(0)
                print(log.read()[-12000:])
                raise
            finally:
                if client:
                    client.terminate()
                    client.wait(timeout=5)
                if os.name == "posix":
                    try:
                        os.killpg(studio.pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                else:
                    studio.terminate()
                try:
                    studio.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    studio.kill()
                    studio.wait()


if __name__ == "__main__":
    main()
