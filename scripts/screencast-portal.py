#!/usr/bin/env python3
"""Wayland xdg-desktop-portal ScreenCast -> PipeWire Virtual Camera relay.

Requests a native GPU-accelerated ScreenCast session (monitor or window) via
org.freedesktop.portal.ScreenCast with persist_mode=2 (saves restore token to
~/.config/sunbird-orca/screencast.token) and relays frames into Orca_Virtual_Camera.
"""
import argparse
import os
import pathlib
import signal
import sys
import uuid

import gi

gi.require_version("Gst", "1.0")
from gi.repository import Gio, GLib, Gst  # noqa: E402

PORTAL_BUS = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"
SCREENCAST_IFACE = "org.freedesktop.portal.ScreenCast"
REQUEST_IFACE = "org.freedesktop.portal.Request"
TOKEN_FILE = pathlib.Path.home() / ".config/sunbird-orca/screencast.token"


def load_restore_token():
    if TOKEN_FILE.exists():
        tok = TOKEN_FILE.read_text(encoding="utf-8").strip()
        if tok:
            return tok
    return None


def save_restore_token(token: str):
    if not token:
        return
    TOKEN_FILE.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    TOKEN_FILE.write_text(token + "\n", encoding="utf-8")
    os.chmod(TOKEN_FILE, 0o600)


class ScreenCastRelay:
    def __init__(self, source_type: int):
        self.source_type = source_type
        self.loop = GLib.MainLoop()
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        self.sender = self.bus.get_unique_name()[1:].replace(".", "_")
        self.session_handle = None
        self.pipeline = None
        self.pw_fd = None

    def start(self):
        tok = f"orca_{uuid.uuid4().hex[:12]}"
        sess_tok = f"orca_sess_{uuid.uuid4().hex[:12]}"
        req_path = f"/org/freedesktop/portal/desktop/request/{self.sender}/{tok}"
        self._subscribe_once(req_path, self._on_create_session)
        opts = {
            "handle_token": GLib.Variant("s", tok),
            "session_handle_token": GLib.Variant("s", sess_tok),
        }
        self.bus.call_sync(
            PORTAL_BUS, PORTAL_PATH, SCREENCAST_IFACE, "CreateSession",
            GLib.Variant("(a{sv})", (opts,)), None, Gio.DBusCallFlags.NONE, -1, None,
        )
        signal.signal(signal.SIGTERM, lambda *_: self.stop())
        signal.signal(signal.SIGINT, lambda *_: self.stop())
        self.loop.run()

    def _subscribe_once(self, req_path, cb):
        holder = [None]

        def handler(_c, _s, _p, _i, _sig, params):
            if holder[0] is not None:
                self.bus.signal_unsubscribe(holder[0])
            code, results = params.unpack()
            cb(code, results)

        holder[0] = self.bus.signal_subscribe(
            PORTAL_BUS, REQUEST_IFACE, "Response", req_path, None, Gio.DBusSignalFlags.NONE, handler
        )

    def _on_create_session(self, code, results):
        if code != 0:
            print(f"CreateSession failed: {code}", file=sys.stderr, flush=True)
            self.stop()
            return
        self.session_handle = results["session_handle"]
        tok = f"orca_{uuid.uuid4().hex[:12]}"
        req_path = f"/org/freedesktop/portal/desktop/request/{self.sender}/{tok}"
        self._subscribe_once(req_path, self._on_select_sources)
        opts = {
            "handle_token": GLib.Variant("s", tok),
            "types": GLib.Variant("u", self.source_type),
            "multiple": GLib.Variant("b", False),
            "cursor_mode": GLib.Variant("u", 2),  # Embedded cursor
            "persist_mode": GLib.Variant("u", 2),  # Persist until explicitly revoked
        }
        restore = load_restore_token()
        if restore:
            opts["restore_token"] = GLib.Variant("s", restore)
        self.bus.call_sync(
            PORTAL_BUS, PORTAL_PATH, SCREENCAST_IFACE, "SelectSources",
            GLib.Variant("(oa{sv})", (self.session_handle, opts)), None, Gio.DBusCallFlags.NONE, -1, None,
        )

    def _on_select_sources(self, code, _results):
        if code != 0:
            print(f"SelectSources failed: {code}", file=sys.stderr, flush=True)
            self.stop()
            return
        tok = f"orca_{uuid.uuid4().hex[:12]}"
        req_path = f"/org/freedesktop/portal/desktop/request/{self.sender}/{tok}"
        self._subscribe_once(req_path, self._on_start)
        opts = {"handle_token": GLib.Variant("s", tok)}
        self.bus.call_sync(
            PORTAL_BUS, PORTAL_PATH, SCREENCAST_IFACE, "Start",
            GLib.Variant("(osa{sv})", (self.session_handle, "", opts)), None, Gio.DBusCallFlags.NONE, -1, None,
        )

    def _on_start(self, code, results):
        if code != 0:
            print(f"ScreenCast Start cancelled/failed: {code}", file=sys.stderr, flush=True)
            self.stop()
            return
        if "restore_token" in results:
            save_restore_token(results["restore_token"])
        streams = results.get("streams", [])
        if not streams:
            print("No ScreenCast streams returned", file=sys.stderr, flush=True)
            self.stop()
            return
        node_id, props = streams[0]
        res, fd_list = self.bus.call_with_unix_fd_list_sync(
            PORTAL_BUS, PORTAL_PATH, SCREENCAST_IFACE, "OpenPipeWireRemote",
            GLib.Variant("(oa{sv})", (self.session_handle, {})), None, Gio.DBusCallFlags.NONE, -1, None, None,
        )
        fd_idx = res.unpack()[0]
        self.pw_fd = fd_list.get(fd_idx)
        print(f"STREAM_STARTED node_id={node_id} props={props}", flush=True)
        self._launch_pipeline(self.pw_fd, node_id)

    def _launch_pipeline(self, fd: int, node_id: int):
        Gst.init(None)
        desc = (
            f"pipewiresrc fd={fd} path={node_id} do-timestamp=true ! "
            f"videoconvert ! "
            f"video/x-raw,format=I420 ! "
            f"pipewiresink stream-properties=p,media.class=Video/Source,media.role=Camera,"
            f"node.name=orca_virtual_cam,node.description=Orca_Virtual_Camera"
        )
        self.pipeline = Gst.parse_launch(desc)
        self.pipeline.set_state(Gst.State.PLAYING)

    def stop(self):
        if self.pipeline:
            self.pipeline.set_state(Gst.State.NULL)
            self.pipeline = None
        if self.pw_fd is not None:
            try:
                os.close(self.pw_fd)
            except OSError:
                pass
            self.pw_fd = None
        if self.loop.is_running():
            self.loop.quit()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--source-type", type=int, default=1, help="1=Monitor, 2=Window")
    parser.add_argument("--check", action="store_true", help="Verify GI/Gst/DBus imports and exit")
    args = parser.parse_args()
    if args.check:
        Gst.init(None)
        print("OK: ScreenCast portal helper ready")
        return
    ScreenCastRelay(args.source_type).start()


if __name__ == "__main__":
    main()
