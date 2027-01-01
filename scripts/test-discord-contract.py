"""Exercise the release binary using a loopback Phoenix bridge contract fixture."""

import argparse
import http.server
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import threading
import time
import urllib.request

IDENTIFIER = "123456789012345678"
THREAD_MEMBERS = f"/discord/channels/{IDENTIFIER}/thread-members?with_member=true&limit=3"
POLL_VOTERS = f"/discord/channels/{IDENTIFIER}/polls/{IDENTIFIER}/answers/2?limit=5"


class PhoenixBridgeFixture(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def respond(self):
        auth = self.headers.get("Authorization")
        if auth != f"Bearer {self.server.token}":
            self.send_error(401)
            return
        body = None
        length = int(self.headers.get("Content-Length", "0"))
        if length > 0:
            body = json.loads(self.rfile.read(length))
        self.server.calls.append((self.command, self.path, body))
        expected = {
            "/health": {"ok": True, "pluginConnected": True},
            THREAD_MEMBERS: {
                "ok": True,
                "result": {"status": 200, "body": json.dumps([{"user_id": IDENTIFIER}])},
            },
            POLL_VOTERS: {
                "ok": True,
                "result": {"status": 200, "body": json.dumps({"users": []})},
            },
            "/discord/client/HOST_INFO": {"ok": True, "result": {"os": "linux"}},
        }
        if self.path not in expected:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(expected[self.path]).encode())

    do_GET = respond
    do_POST = respond


def request(method, params=None):
    return {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}


def initialize(transport, expected_tools=303):
    result = transport(
        request(
            "initialize",
            {
                "protocolVersion": "2025-11-25",
                "clientInfo": {"name": "discord-contract", "version": "1"},
                "capabilities": {},
            },
        )
    )
    assert result["result"]["protocolVersion"] == "2025-11-25"
    caps = result["result"]["capabilities"]
    assert "logging" in caps and "completions" in caps
    assert transport(request("logging/setLevel", {"level": "info"}))["result"] == {}
    comp = transport(
        request(
            "completion/complete",
            {
                "ref": {"type": "ref/prompt", "name": "channel_digest"},
                "argument": {"name": "language", "value": "En"},
            },
        )
    )["result"]["completion"]
    assert "English" in comp["values"]
    tools = transport(request("tools/list"))["result"]["tools"]
    names = {tool["name"] for tool in tools}
    assert len(names) == len(tools)
    assert len(tools) == expected_tools, f"expected {expected_tools} tools, got {len(tools)}"
    for tool in tools:
        assert "annotations" in tool
    if expected_tools == 303:
        assert {
            "discord_health",
            "discord_me",
            "discord_guilds",
            "discord_messages",
            "discord_send",
            "discord_sql",
            "discord_events",
            "phoenix_host_info",
            "phoenix_voice_action",
            "phoenix_share_screen",
            "phoenix_set_voice_status",
            "phoenix_request_as",
            "phoenix_set_image_lens",
            "phoenix_set_dm_list",
            "phoenix_send_friend_request",
            "phoenix_search_channel_messages",
            "phoenix_list_thread_members",
            "phoenix_list_poll_answer_voters",
            "phoenix_list_audit_logs",
            "phoenix_send_soundboard_sound",
            "phoenix_local_user_settings",
            "phoenix_get_user_profile",
            "phoenix_list_saved_messages",
            "phoenix_vote_poll",
            "phoenix_modify_guild",
            "media_screenshot",
            "media_play_to_call",
            "phoenix_start_dm_call",
            "phoenix_dm_call_status",
            "phoenix_end_dm_call",
        } <= names
    return len(tools)


def call(transport, name, arguments, expected_error=None):
    result = transport(
        request("tools/call", {"name": name, "arguments": arguments})
    )["result"]
    text = result["content"][0]["text"]
    if expected_error:
        assert result.get("isError") and expected_error in text, (name, text)
        return None
    assert not result.get("isError"), (name, text)
    return json.loads(text)


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def verify_stdio(binary, env):
    with subprocess.Popen(
        [binary, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env
    ) as process:
        try:
            def stdio(packet):
                process.stdin.write(json.dumps(packet) + "\n")
                process.stdin.flush()
                return json.loads(process.stdout.readline())

            count = initialize(stdio, expected_tools=303)
            assert call(stdio, "discord_health", {}) == {"ok": True, "pluginConnected": True}
            assert call(stdio, "phoenix_list_thread_members", {
                "thread_id": IDENTIFIER, "limit": 3
            }) == {"status": 200, "data": [{"user_id": IDENTIFIER}]}
            assert call(stdio, "phoenix_host_info", {}) == {"os": "linux"}
            call(stdio, "discord_delete", {
                "channel_id": IDENTIFIER, "message_id": IDENTIFIER, "confirm": False
            }, expected_error="confirm=true")
            return count
        finally:
            stop(process)


def verify_core_toolset(binary, env):
    with subprocess.Popen(
        [binary, "mcp", "--toolset", "core", "--compact-schemas"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        env=env,
    ) as process:
        try:
            def stdio(packet):
                process.stdin.write(json.dumps(packet) + "\n")
                process.stdin.flush()
                return json.loads(process.stdout.readline())

            tools = stdio(request("tools/list"))["result"]["tools"]
            assert 10 <= len(tools) <= 30, f"unexpected core toolset size: {len(tools)}"
            return len(tools)
        finally:
            stop(process)


def verify_http(binary, env):
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    bearer = secrets.token_urlsafe(32)
    headers = {
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
        "Authorization": f"Bearer {bearer}",
    }
    base = f"http://127.0.0.1:{port}"
    http_env = dict(
        env,
        MCP_HTTP_HOST="127.0.0.1",
        MCP_HTTP_PORT=str(port),
        MCP_HTTP_BEARER_TOKEN=bearer,
    )
    with subprocess.Popen([binary, "mcp-http"], env=http_env) as process:
        try:
            for _ in range(50):
                if process.poll() is not None:
                    raise RuntimeError("MCP HTTP process exited before serving")
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                        break
                except OSError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("MCP HTTP did not become ready")

            def http(packet):
                message = urllib.request.Request(
                    f"{base}/mcp", data=json.dumps(packet).encode(), headers=headers
                )
                with urllib.request.urlopen(message, timeout=5) as response:
                    if response.headers.get("MCP-Session-Id"):
                        headers["MCP-Session-Id"] = response.headers["MCP-Session-Id"]
                        headers["MCP-Protocol-Version"] = "2025-11-25"
                    return json.load(response)

            count = initialize(http, expected_tools=303)
            assert call(http, "phoenix_list_poll_answer_voters", {
                "channel_id": IDENTIFIER, "message_id": IDENTIFIER, "answer_id": 2, "limit": 5
            }) == {"status": 200, "data": {"users": []}}
            return count
        finally:
            stop(process)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve(strict=True)
    bridge_token = secrets.token_hex(32)
    with (
        tempfile.TemporaryDirectory(prefix="discord-mcp-contract-") as config,
        http.server.ThreadingHTTPServer(("127.0.0.1", 0), PhoenixBridgeFixture) as fixture,
    ):
        fixture.calls = []
        fixture.token = bridge_token
        thread = threading.Thread(target=fixture.serve_forever, daemon=True)
        thread.start()
        try:
            env = dict(
                os.environ,
                SUNBIRD_ORCA_CONFIG_DIR=config,
                ORCA_BRIDGE_TOKEN=bridge_token,
                SUNBIRD_ORCA_BRIDGE=f"http://127.0.0.1:{fixture.server_port}",
            )
            stdio_count = verify_stdio(binary, env)
            http_count = verify_http(binary, env)
            core_count = verify_core_toolset(binary, env)
            assert stdio_count == 303
            assert http_count == 303
            for args in (["--version"], ["--help"], ["cli", "help"], ["doctor"]):
                res = subprocess.run(
                    [binary, *args], capture_output=True, text=True, check=True, env=env
                )
                assert res.stdout.strip()
            assert [c[:2] for c in fixture.calls[:4]] == [
                ("GET", "/health"),
                ("GET", THREAD_MEMBERS),
                ("POST", "/discord/client/HOST_INFO"),
                ("GET", POLL_VOTERS),
            ]
            print(
                f"Discord Phoenix contract fixture passed on stdio and HTTP "
                f"({stdio_count} tools, core toolset: {core_count})"
            )
        finally:
            fixture.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    main()
