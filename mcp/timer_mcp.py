#!/usr/bin/env python3
"""Stdio MCP bridge for the fork's attempt lifecycle. Python standard library only."""

import argparse
import fcntl
import json
import plistlib
from pathlib import Path
import socket
import subprocess
import sys
import time

MAX_MESSAGE = 1024 * 1024
PROTOCOL_VERSION = "2025-06-18"
DEFAULT_APP = Path.home() / "Applications/LiveSplit.app"


def tool(name, description, path=False, required=False):
    schema = {"type": "object", "properties": {}, "additionalProperties": False}
    if path:
        schema["properties"]["path"] = {
            "type": "string", "minLength": 1, "maxLength": 4096,
            "description": "Absolute path ending in .lsattempt",
        }
    if required:
        schema["required"] = ["path"]
    return {"name": name, "description": description, "inputSchema": schema,
            "annotations": {"readOnlyHint": False, "destructiveHint": name == "save_attempt",
                            "openWorldHint": False}}


TOOLS = [
    tool("launch_timer", "Launch the configured macOS timer app and wait for its control server. Reuse an already running compatible timer. Does not start/resume the clock; autosplitter updates wait for manual Start/Resume. macOS may request administrator authentication."),
    tool("save_attempt", "Pause and atomically save the unfinished attempt. Omit path to update the current document; provide an absolute .lsattempt path for the first save or Save As. Refuses to replace another existing document. Remains paused on write failure.", path=True),
    tool("load_attempt", "Load an absolute .lsattempt path into an idle timer. Restores its embedded route, clocks, progress and autosplitter settings, paused. Refuses an active attempt; the referenced WASM file must remain available. Does not launch the app.", path=True, required=True),
    tool("close_timer", "Close the timer and wait for shutdown. Refuses running/unsaved attempts, unsaved layout/splits, or open editors. Save the attempt first; layout/splits changes must be saved in the app. Never discards changes or clicks dialogs."),
]
COMMANDS = {"save_attempt": "saveAttempt", "load_attempt": "loadAttempt", "close_timer": "closeTimer"}


class RpcError(Exception):
    def __init__(self, code, message):
        self.code = code
        super().__init__(message)


class TimerUnavailable(ValueError):
    pass


def timer_request(port, command, arguments=None):
    payload = (json.dumps({"command": command, **(arguments or {})}) + "\n").encode()
    if len(payload) > 64 * 1024:
        raise ValueError("Timer request exceeds 64 KiB")
    try:
        connection = socket.create_connection(("127.0.0.1", port), timeout=2)
    except ConnectionRefusedError as error:
        raise TimerUnavailable("Timer is not running; use launch_timer first") from error
    try:
        with connection:
            connection.settimeout(15)
            connection.sendall(payload)
            with connection.makefile("rb") as reader:
                line = reader.readline(MAX_MESSAGE + 1)
        if not line or len(line) > MAX_MESSAGE or not line.endswith(b"\n"):
            raise ValueError("Incomplete or oversized timer response; check the app before retrying")
        response = json.loads(line)
        if not isinstance(response, dict):
            raise ValueError("Invalid timer response")
        if "error" in response:
            detail = response["error"]
            raise ValueError(str(detail.get("message", detail) if isinstance(detail, dict) else detail))
        state = response.get("success")
        if not isinstance(state, dict) or state.get("app") != "livesplit-one-druid" or state.get("mcp_version") != 1:
            raise ValueError("This timer does not support the new MCP; install a build with attempt lifecycle MCP support")
        return state
    except (OSError, UnicodeError) as error:
        raise ValueError(f"Timer communication failed: {error}. Check the app before retrying; a timed-out save/load may have completed.") from error


def launch_timer(port, app):
    try:
        return {**timer_request(port, "getAppStatus"), "already_running": True}
    except TimerUnavailable:
        pass
    if sys.platform != "darwin":
        raise ValueError("launch_timer currently supports the macOS app only")
    binary = Path(app) / "Contents/MacOS/LiveSplitOne"
    if not binary.is_file():
        raise ValueError(f"Timer executable not found: {binary}")
    with (Path(app) / "Contents/Info.plist").open("rb") as file:
        info = plistlib.load(file)
    if info.get("LiveSplitMCPVersion") != 1 or info.get("LiveSplitMCPPort") != port:
        raise ValueError("The configured app is not an MCP build for this port; choose the MCP Demo app and port 16835")
    support = Path.home() / "Library/Application Support/LiveSplit MCP"
    support.mkdir(parents=True, exist_ok=True)
    # Serialize launches across MCP processes so two clients cannot open duplicate timers.
    with (support / "mcp-launch.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ValueError("Another MCP client is launching the timer; wait for it to finish") from error
        try:
            return {**timer_request(port, "getAppStatus"), "already_running": True}
        except TimerUnavailable:
            pass
        try:
            subprocess.run(["/usr/bin/open", "-a", str(app)],
                           check=True, capture_output=True, text=True, timeout=10)
        except subprocess.CalledProcessError as error:
            raise ValueError(f"macOS could not launch the timer: {error.stderr.strip()}") from error
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline:
            try:
                return {**timer_request(port, "getAppStatus"), "already_running": False}
            except TimerUnavailable:
                time.sleep(0.2)
        raise ValueError("Timer did not become ready. Check the app launch log and macOS authentication prompt before retrying")


def close_timer(port):
    state = timer_request(port, "closeTimer")
    if state.get("close_requested") is not True:
        raise ValueError("Timer did not acknowledge the close request")
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.5):
                pass
        except ConnectionRefusedError:
            return {"closed": True, "pid": state.get("pid")}
        time.sleep(0.1)
    raise ValueError("Timer acknowledged close but is still reachable; it may have new unsaved changes. Check the app.")


def call_tool(name, port, arguments, app):
    try:
        if name == "launch_timer":
            state = launch_timer(port, app)
        elif name == "close_timer":
            state = close_timer(port)
        else:
            state = timer_request(port, COMMANDS[name], arguments)
        return {"content": [{"type": "text", "text": json.dumps(state)}],
                "structuredContent": state, "isError": False}
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        return {"content": [{"type": "text", "text": str(error)}], "isError": True}


def handle(request, port, initialized, app=DEFAULT_APP):
    if not isinstance(request, dict) or request.get("jsonrpc") != "2.0" or not isinstance(request.get("method"), str):
        raise RpcError(-32600, "Invalid JSON-RPC request")
    if "id" not in request:
        return None
    method = request["method"]
    params = request.get("params", {})
    if not isinstance(params, dict):
        raise RpcError(-32602, "params must be an object")
    if method == "initialize":
        return {"protocolVersion": PROTOCOL_VERSION, "capabilities": {"tools": {}},
                "serverInfo": {"name": "livesplit-attempts", "version": "0.1.0"},
                "instructions": "Launch opens the app without starting/resuming clocks. Save pauses; load requires idle and restores paused. Close refuses unsaved changes. Never retry a timed-out mutation blindly."}
    if method == "ping":
        return {}
    if not initialized:
        raise RpcError(-32000, "Initialize the MCP server first")
    if method == "tools/list":
        return {"tools": TOOLS}
    if method == "tools/call":
        name = params.get("name")
        if not isinstance(name, str) or name not in {tool["name"] for tool in TOOLS}:
            raise RpcError(-32602, "Unknown timer tool")
        arguments = params.get("arguments", {})
        if not isinstance(arguments, dict) or set(arguments) - ({"path"} if name in ("save_attempt", "load_attempt") else set()):
            raise RpcError(-32602, "Unexpected tool arguments")
        path = arguments.get("path")
        if "path" in arguments or name == "load_attempt":
            if not isinstance(path, str) or not 1 <= len(path) <= 4096 or "\0" in path or not Path(path).is_absolute() or Path(path).suffix != ".lsattempt":
                raise RpcError(-32602, "Provide an absolute path ending in .lsattempt (maximum 4096 characters)")
        return call_tool(name, port, arguments, app)
    raise RpcError(-32601, "Method not found")


def serve(port, app):
    initialized = False
    while True:
        line = sys.stdin.buffer.readline(MAX_MESSAGE + 1)
        if not line:
            return
        request = None
        try:
            if len(line) > MAX_MESSAGE:
                raise RpcError(-32600, "Message is too large")
            try:
                request = json.loads(line)
            except (ValueError, UnicodeError):
                raise RpcError(-32700, "Invalid JSON")
            result = handle(request, port, initialized, app)
            if result is None:
                continue
            initialized |= request["method"] == "initialize"
            response = {"jsonrpc": "2.0", "id": request["id"], "result": result}
        except RpcError as error:
            response = {"jsonrpc": "2.0", "id": request.get("id") if isinstance(request, dict) else None,
                        "error": {"code": error.code, "message": str(error)}}
        print(json.dumps(response), flush=True)
        if len(line) > MAX_MESSAGE:
            return


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=16834)
    parser.add_argument("--app", type=Path, default=DEFAULT_APP)
    args = parser.parse_args()
    if not 1 <= args.port <= 65535:
        parser.error("port must be between 1 and 65535")
    try:
        serve(args.port, args.app)
    except BrokenPipeError:
        pass
