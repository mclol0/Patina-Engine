"""Drive the running Linux Harbor game as a separate AT-SPI client."""

import json
import subprocess
import sys
import time

import dbus

BUS = "org.a11y.Bus"
ACCESS = "org.a11y.atspi.Accessible"
ACTION = "org.a11y.atspi.Action"
REGISTRY = ("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root")
PROPS = "org.freedesktop.DBus.Properties"
# AT-SPI Role enum in the wire protocol.
BUTTON, STATUS, TEXT, ENTRY = 43, 54, 61, 79


def walk(bus):
    found = {}
    todo = [REGISTRY]
    seen = set()
    while todo:
        ref = tuple(map(str, todo.pop()))
        if ref in seen or not ref[0]:
            continue
        seen.add(ref)
        obj = bus.get_object(*ref, introspect=False)
        try:
            props = dbus.Interface(obj, PROPS)
            name = str(props.Get(ACCESS, "Name"))
            role = int(obj.GetRole(dbus_interface=ACCESS))
            if name:
                found[(name, role)] = obj
            todo.extend(obj.GetChildren(dbus_interface=ACCESS))
        except dbus.DBusException:
            # Objects can disappear when the retained menu installs its next page.
            continue
    return found


def run(executable):
    session = dbus.SessionBus()
    service = session.get_object(BUS, "/org/a11y/bus")
    service.Set("org.a11y.Status", "IsEnabled", dbus.Boolean(True), dbus_interface=PROPS)
    service.Set("org.a11y.Status", "ScreenReaderEnabled", dbus.Boolean(True), dbus_interface=PROPS)
    address = str(service.GetAddress(dbus_interface=BUS))
    bus = dbus.bus.BusConnection(address)
    with subprocess.Popen([executable]) as game:
        try:
            def wait_for(name, roles):
                deadline = time.monotonic() + 25
                while time.monotonic() < deadline:
                    if game.poll() is not None:
                        raise RuntimeError(f"Harbor exited with {game.returncode}")
                    tree = walk(bus)
                    for role in roles:
                        if obj := tree.get((name, role)):
                            return role, obj
                    time.sleep(0.1)
                raise RuntimeError(f"Missing {name!r} in the native tree {sorted(tree)}")

            field_role, _ = wait_for("Sailor name", [ENTRY, TEXT])
            button_role, button = wait_for("Speak to the ferryman", [BUTTON])
            assert button.DoAction(0, dbus_interface=ACTION)
            _, back = wait_for("Return to office", [BUTTON])
            captions = ["Harbor bell: Two bells ring.", "Ferryman: The tide is turning."]
            for name in captions:
                wait_for(name, [STATUS])
            assert back.DoAction(0, dbus_interface=ACTION)
            wait_for("Sailor name", [ENTRY, TEXT])
            print(json.dumps({"textbox": field_role, "button": button_role, "captions": captions}))
        finally:
            game.terminate()
            try:
                game.wait(timeout=3)
            except subprocess.TimeoutExpired:
                game.kill()


if __name__ == "__main__":
    run(sys.argv[1])
