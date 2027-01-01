#!/usr/bin/env python3
"""Private-bus fixture: expose only portal permission methods and deny input."""
from gi.repository import Gio, GLib
import sys

xml = """
<node>
 <interface name="org.freedesktop.portal.InputCapture">
  <property name="version" type="u" access="read"/>
  <property name="SupportedCapabilities" type="u" access="read"/>
  <method name="CreateSession"><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
 </interface>
 <interface name="org.freedesktop.portal.RemoteDesktop">
  <property name="version" type="u" access="read"/>
  <property name="AvailableDeviceTypes" type="u" access="read"/>
  <method name="CreateSession"><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="SelectDevices"><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="Start"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
 </interface>
 <interface name="org.freedesktop.portal.ScreenCast">
  <property name="version" type="u" access="read"/>
  <property name="AvailableSourceTypes" type="u" access="read"/>
 </interface>
 <interface name="org.freedesktop.portal.Clipboard">
  <method name="RequestClipboard"><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/></method>
 </interface>
</node>
"""
root = "/org/freedesktop/portal/desktop"
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
bus.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
              "RequestName", GLib.Variant("(su)", ("org.freedesktop.portal.Desktop", 0)), None, Gio.DBusCallFlags.NONE, 1000, None)
node = Gio.DBusNodeInfo.new_for_xml(xml)
loop = GLib.MainLoop()
session_node = Gio.DBusNodeInfo.new_for_xml("""
<node><interface name="org.freedesktop.portal.Session">
 <method name="Close"/><signal name="Closed"><arg type="a{sv}"/></signal>
</interface></node>""")
request_node = Gio.DBusNodeInfo.new_for_xml("""
<node><interface name="org.freedesktop.portal.Request">
 <method name="Close"/><signal name="Response"><arg type="u"/><arg type="a{sv}"/></signal>
</interface></node>""")

def close(conn, sender, path, iface, method, params, invocation):
    invocation.return_value(GLib.Variant("()", ()))
    if iface.endswith("Session"):
        conn.emit_signal(sender, path, iface, "Closed", GLib.Variant("(a{sv})", ({},)))


def prop(conn, sender, path, iface, name):
    return GLib.Variant("u", 2 if name == "version" else 3)

def call(conn, sender, path, iface, method, params, invocation):
    values = params.unpack()
    options = values[-1]
    print(iface.rsplit(".", 1)[1], method, repr(options), flush=True)
    if method == "RequestClipboard":
        print("FORBIDDEN CLIPBOARD REQUEST", flush=True)
        invocation.return_dbus_error("org.freedesktop.portal.Error.NotAllowed", "fixture denies clipboard")
        return
    if not isinstance(options, dict):
        invocation.return_dbus_error("org.freedesktop.portal.Error.Failed", "invalid options")
        return
    if options.get("persist_mode", 0) != 0 or "restore_token" in options:
        print("FORBIDDEN PERSISTENCE", flush=True)
        invocation.return_dbus_error("org.freedesktop.portal.Error.NotAllowed", "fixture denies persistence")
        return
    name = sender[1:].replace(".", "_")
    handle = root + "/request/" + name + "/" + options.get("handle_token", "request")
    session = root + "/session/" + name + "/" + options.get("session_handle_token", "session")
    response = 1 if iface.endswith("InputCapture") or method == "Start" else 0
    results = {"session_handle": GLib.Variant("o", session)} if method == "CreateSession" and response == 0 else {}
    conn.register_object(handle, request_node.interfaces[0], close, None, None)
    if results:
        conn.register_object(session, session_node.interfaces[0], close, None, None)
    invocation.return_value(GLib.Variant("(o)", (handle,)))
    def answer():
        print("Responding", iface.rsplit(".", 1)[1], method, response, flush=True)
        conn.emit_signal(sender, handle, "org.freedesktop.portal.Request", "Response", GLib.Variant("(ua{sv})", (response, results)))
        if method == "Start" and response != 0:
            # Like a compositor denying a start, close the already-created session.
            def closed():
                conn.emit_signal(sender, values[0], "org.freedesktop.portal.Session", "Closed", GLib.Variant("(a{sv})", ({},)))
                return GLib.SOURCE_REMOVE
            GLib.timeout_add(50, closed)
        return GLib.SOURCE_REMOVE
    GLib.timeout_add(200, answer)

for iface in node.interfaces:
    bus.register_object(root, iface, call, prop, None)
print("READY", flush=True)
loop.run()
