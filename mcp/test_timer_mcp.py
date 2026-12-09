import json
import plistlib
from pathlib import Path
import socketserver
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest import mock

import timer_mcp as mcp

STATE = {"app": "livesplit-one-druid", "mcp_version": 1, "pid": 123,
         "phase": "Paused", "attempt_path": "/tmp/run.lsattempt",
         "attempt_unsaved": False, "current_time": {"real_time_ms": 10, "game_time_ms": 9}}


def request(method, id=1, **params):
    return {"jsonrpc": "2.0", "id": id, "method": method, "params": params}


def client(messages, port):
    result = subprocess.run(
        [sys.executable, str(Path(mcp.__file__)), "--port", str(port)],
        input="".join((m if isinstance(m, str) else json.dumps(m)) + "\n" for m in messages),
        text=True, capture_output=True, timeout=10,
    )
    assert result.returncode == 0, result.stderr
    assert result.stderr == "", result.stderr
    return [json.loads(line) for line in result.stdout.splitlines()]


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        payload = json.loads(self.rfile.readline())
        self.server.requests.append(payload)
        command = payload["command"]
        response = self.server.responses.get(command, {"success": STATE})
        if command == "closeTimer" and "error" not in response:
            response = {"success": {**STATE, "close_requested": True}}
        self.wfile.write((json.dumps(response) + "\n").encode())
        self.wfile.flush()
        if command == "closeTimer" and "error" not in response:
            self.server.shutdown()
            self.server.server_close()


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True


class TimerMcpTests(unittest.TestCase):
    def setUp(self):
        self.server = Server(("127.0.0.1", 0), Handler)
        self.server.requests = []
        self.server.responses = {}
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.port = self.server.server_address[1]

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()

    def test_all_four_tools_through_stdio_and_tcp(self):
        replies = client([
            request("initialize"),
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            request("tools/list", 2),
            request("tools/call", 3, name="launch_timer"),
            request("tools/call", 4, name="save_attempt", arguments={"path": "/tmp/日本語 run.lsattempt"}),
            request("tools/call", 5, name="save_attempt"),
            request("tools/call", 6, name="load_attempt", arguments={"path": "/tmp/日本語 run.lsattempt"}),
            request("tools/call", 7, name="close_timer"),
        ], self.port)
        self.assertEqual(len(replies[1]["result"]["tools"]), 4)
        self.assertTrue(all(not r["result"]["isError"] for r in replies[2:]))
        self.assertTrue(replies[2]["result"]["structuredContent"]["already_running"])
        self.assertTrue(replies[-1]["result"]["structuredContent"]["closed"])
        self.assertEqual(self.server.requests, [
            {"command": "getAppStatus"},
            {"command": "saveAttempt", "path": "/tmp/日本語 run.lsattempt"},
            {"command": "saveAttempt"},
            {"command": "loadAttempt", "path": "/tmp/日本語 run.lsattempt"},
            {"command": "closeTimer"},
        ])

    def test_refusals_are_tool_errors_without_retries(self):
        for command in ["saveAttempt", "loadAttempt", "closeTimer"]:
            self.server.responses[command] = {"error": {"message": "Unsaved changes; save first"}}
        replies = client([request("initialize")] + [
            request("tools/call", i + 2, name=name, arguments=args) for i, (name, args) in enumerate([
                ("save_attempt", {}), ("load_attempt", {"path": "/tmp/a.lsattempt"}), ("close_timer", {})])], self.port)
        self.assertTrue(all(r["result"]["isError"] for r in replies[1:]))
        self.assertEqual(len(self.server.requests), 3)

    def test_invalid_paths_and_arguments_never_reach_timer(self):
        cases = [("load_attempt", {}), ("load_attempt", {"path": "relative.lsattempt"}),
                 ("save_attempt", {"path": "/tmp/a.lss"}), ("save_attempt", {"path": None}),
                 ("save_attempt", {"path": "/tmp/a\0.lsattempt"}),
                 ("close_timer", {"force": True}), ("launch_timer", {"app": "/tmp/a.app"}),
                 ("save_attempt", {"command": "reset"}), ("reset", {})]
        replies = client([request("initialize")] + [request("tools/call", i + 2, name=n, arguments=a)
                                                   for i, (n, a) in enumerate(cases)], self.port)
        self.assertTrue(all(r["error"]["code"] == -32602 for r in replies[1:]))
        self.assertEqual(self.server.requests, [])

    def test_malformed_rpc_and_initialization(self):
        replies = client(["{bad", [], request("tools/list"), request("initialize", 2),
                          request("ping", 3), request("unknown", 4)], self.port)
        self.assertEqual([r["error"]["code"] for r in replies[:3]], [-32700, -32600, -32000])
        self.assertEqual(replies[4]["result"], {})
        self.assertEqual(replies[5]["error"]["code"], -32601)

    def test_incompatible_running_app_does_not_launch_another(self):
        self.server.responses["getAppStatus"] = {"success": {"phase": "Paused"}}
        with mock.patch.object(mcp.subprocess, "run") as launch:
            result = mcp.call_tool("launch_timer", self.port, {}, mcp.DEFAULT_APP)
        self.assertTrue(result["isError"])
        launch.assert_not_called()

    def test_launch_opens_configured_bundle_instead_of_bypassing_its_launcher(self):
        with tempfile.TemporaryDirectory() as temporary:
            app = Path(temporary) / "Timer With Spaces.app"
            binary = app / "Contents/MacOS/LiveSplitOne"
            binary.parent.mkdir(parents=True)
            binary.touch()
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps({"LiveSplitMCPVersion": 1, "LiveSplitMCPPort": 16834}))
            with mock.patch.object(mcp.Path, "home", return_value=Path(temporary)), \
                 mock.patch.object(mcp.sys, "platform", "darwin"), \
                 mock.patch.object(mcp, "timer_request", side_effect=[mcp.TimerUnavailable(), mcp.TimerUnavailable(), STATE]), \
                 mock.patch.object(mcp.subprocess, "run") as launch:
                state = mcp.launch_timer(16834, app)
            self.assertFalse(state["already_running"])
            args = launch.call_args.args[0]
            self.assertEqual(args, ["/usr/bin/open", "-a", str(app)])

    def test_failed_launch_returns_error_without_retry(self):
        with tempfile.TemporaryDirectory() as temporary:
            app = Path(temporary) / "Test.app"
            binary = app / "Contents/MacOS/LiveSplitOne"
            binary.parent.mkdir(parents=True)
            binary.touch()
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps({"LiveSplitMCPVersion": 1, "LiveSplitMCPPort": 16834}))
            with mock.patch.object(mcp.Path, "home", return_value=Path(temporary)), \
                 mock.patch.object(mcp.sys, "platform", "darwin"), \
                 mock.patch.object(mcp, "timer_request", side_effect=mcp.TimerUnavailable()), \
                 mock.patch.object(mcp.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "open", stderr="Launch failed")) as launch:
                result = mcp.call_tool("launch_timer", 16834, {}, app)
            self.assertTrue(result["isError"])
            self.assertIn("Launch failed", result["content"][0]["text"])
            self.assertEqual(launch.call_count, 1)

    def test_wrong_bundle_port_never_launches(self):
        with tempfile.TemporaryDirectory() as temporary:
            app = Path(temporary) / "Test.app"
            binary = app / "Contents/MacOS/LiveSplitOne"
            binary.parent.mkdir(parents=True)
            binary.touch()
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps({"LiveSplitMCPVersion": 1, "LiveSplitMCPPort": 16835}))
            with mock.patch.object(mcp.sys, "platform", "darwin"), \
                 mock.patch.object(mcp, "timer_request", side_effect=mcp.TimerUnavailable()), \
                 mock.patch.object(mcp.subprocess, "run") as launch:
                result = mcp.call_tool("launch_timer", 16834, {}, app)
            self.assertTrue(result["isError"])
            launch.assert_not_called()


if __name__ == "__main__":
    unittest.main()
