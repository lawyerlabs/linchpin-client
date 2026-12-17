#!/usr/bin/env python3
"""Synthetic native Linux acceptance on a private X display and D-Bus session.

Requires PyGObject/AT-SPI, GTK 3, Xvfb, gdbus, gsettings and external ffmpeg.
No tools are linked into or shipped with the product. The runner creates its
own storage, credentials, display, desktop settings and session bus. It never
uses an operator's device credentials or a firm service.
"""
import argparse, ctypes, json, os, select, socket, subprocess, sys, tempfile, time, urllib.request, uuid
from pathlib import Path

p=argparse.ArgumentParser()
p.add_argument('--bin-dir',type=Path,required=True)
p.add_argument('--viewer-dir',type=Path,required=True)
p.add_argument('--evidence',type=Path,required=True)
p.add_argument('--state',type=Path,help=argparse.SUPPRESS)
a=p.parse_args()
a.evidence.mkdir(parents=True,exist_ok=True)
if a.state is None:
    with tempfile.TemporaryDirectory(prefix='share-native-') as t:
        root=Path(t)
        (root/'owned-native-test').touch()
        # Isolated GNOME-like session. Set in the parent so dbus-run-session and any portal it activates inherit it.
        runtime=root/'runtime'
        runtime.mkdir(mode=0o700)
        runtime.chmod(0o700)
        env=dict(os.environ,XDG_CONFIG_HOME=str(root/'config'),XDG_CACHE_HOME=str(root/'cache'),XDG_DATA_HOME=str(root/'data'),XDG_STATE_HOME=str(root/'state'),XDG_RUNTIME_DIR=str(runtime),NO_AT_BRIDGE='0',ACCESSKIT_UNIX_FORCE_ENABLE='1',XDG_CURRENT_DESKTOP='GNOME',DESKTOP_SESSION='gnome',XDG_SESSION_TYPE='x11',GSETTINGS_BACKEND='keyfile')
        # Do not let the operator's keyring daemon, session bus or Wayland compositor leak into the test.
        for key in ['GNOME_KEYRING_CONTROL','GNOME_KEYRING_PID','GPG_AGENT_INFO','SSH_AUTH_SOCK','DBUS_SESSION_BUS_ADDRESS','WAYLAND_DISPLAY','WAYLAND_SOCKET']:env.pop(key,None)
        rd,wr=os.pipe()
        xlog=(root/'xvfb.log').open('w')
        xvfb=subprocess.Popen(['Xvfb','-displayfd',str(wr),'-screen','0','1800x1200x24','-nolisten','tcp'],pass_fds=(wr,),stdout=xlog,stderr=xlog)
        os.close(wr)
        with os.fdopen(rd) as f: display=f.readline().strip()
        if not display: raise RuntimeError('Xvfb did not provide a display')
        env['DISPLAY']=':'+display
        try:
            raise SystemExit(subprocess.run(['dbus-run-session','--',sys.executable,__file__,*sys.argv[1:],'--state',str(root)],env=env).returncode)
        finally:
            xvfb.terminate();xvfb.wait(timeout=10);xlog.close()

import gi
gi.require_version('Atspi','2.0');gi.require_version('Gtk','3.0');gi.require_version('Gdk','3.0')
from gi.repository import Atspi,Gtk,Gdk,GLib
Atspi.init()
for setting in ['IsEnabled','ScreenReaderEnabled']:
    subprocess.run(['gdbus','call','--session','--dest','org.a11y.Bus','--object-path','/org/a11y/bus','--method','org.freedesktop.DBus.Properties.Set','org.a11y.Status',setting,'<true>'],check=True,capture_output=True,text=True)
root=a.state
if not (root/'owned-native-test').is_file(): raise SystemExit('Refusing storage not created by this test runner')
env=dict(os.environ,LINCHPIN_SHARE_CREDENTIALS=str(root/'device.json'))
LONG_NOTE='Synthetic native keyboard message. '+' '.join('Synthetic review sentence %d for constrained layout inspection.'%i for i in range(1,41))
def cmd(binary,*args,input=None):
    r=subprocess.run([str(a.bin_dir/binary),*map(str,args)],input=input,text=True,env=env,capture_output=True,timeout=45)
    if r.returncode:raise AssertionError(binary+' failed: '+str(r.returncode))
    return r.stdout

def admin(*args):return cmd('share-server','admin','--db',root/'service.sqlite',*args)
deployment_id=str(uuid.uuid4())
plan=root/'synthetic-plan.json'
plan.write_text(json.dumps({'deployment_id':deployment_id,'keys':{}}))
admin('plan','provision',deployment_id)
sender=admin('sender','add','--name','Synthetic native sender','--email','sender@example.test').strip()
def enrol_code(sender):
    # The code goes only to the inherited pipe; stdout/stderr must not contain it.
    readfd,writefd=os.pipe()
    child=None
    try:
        child=subprocess.Popen([str(a.bin_dir/'share-server'),'admin','--db',str(root/'service.sqlite'),'enrol','--sender',sender,'--secret-fd',str(writefd)],env=env,pass_fds=(writefd,),stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    finally:
        os.close(writefd)
    try:
        data=b''
        end=time.monotonic()+30
        while b'\n' not in data:
            left=end-time.monotonic()
            if left<=0:raise AssertionError('enrol code pipe timed out')
            if select.select([readfd],[],[],left)[0]:
                chunk=os.read(readfd,256)
                if not chunk:break
                data+=chunk
        out,err=child.communicate(timeout=30)
    finally:
        os.close(readfd)
        if child is not None and child.poll() is None:child.kill();child.wait()
    code=data.decode(errors='replace').strip()
    if child.returncode or not code or code.encode() in out+err:raise AssertionError('enrol did not deliver a code')
    return code
code=enrol_code(sender)
with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
origin='http://127.0.0.1:'+str(port)
log=(root/'service.log').open('w')
server=subprocess.Popen([str(a.bin_dir/'share-server'),'serve','--db',str(root/'service.sqlite'),'--blobs',str(root/'blobs'),'--listen','127.0.0.1:'+str(port),'--public-url',origin,'--viewer-dir',str(a.viewer_dir),'--plan-config',str(plan)],stdout=log,stderr=log,env=env)
app=None

def wait(look,seconds=25):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        try:
            value=look()
            if value is not None and value is not False:return value
        except (GLib.Error,OSError):pass
        time.sleep(.1)
    raise AssertionError('Native acceptance timed out')

def walk(n,d=0):
    if d>24:return
    yield d,n
    try:
        for i in range(n.get_child_count()):
            child=n.get_child_at_index(i)
            if child is not None:yield from walk(child,d+1)
    except GLib.Error:return

def find_app():
    for _,n in walk(Atspi.get_desktop(0)):
        if n.get_role()==Atspi.Role.APPLICATION and n.get_name()=='linchpin-share' and n.get_child_count()>0:return n

def named(name,editable=False):
    for _,n in walk(window):
        if n.get_name()==name and (not editable or n.get_state_set().contains(Atspi.StateType.EDITABLE)):
            if editable or n.get_n_actions()>0:return n

def has(text):return any(text in n.get_name() for _,n in walk(window))
def focus(name,editable=False):
    n=wait(lambda:named(name,editable))
    if not n.get_component_iface().grab_focus():raise AssertionError('Cannot focus '+name)
    wait(lambda:n.get_state_set().contains(Atspi.StateType.FOCUSED))
    return n

def type_into(name,text):
    focus(name,True)
    if not Atspi.generate_keyboard_event(0,text,Atspi.KeySynthType.STRING):raise AssertionError('Cannot type')
    time.sleep(.15)

def activate(name):
    focus(name)
    if not Atspi.generate_keyboard_event(0xff0d,'',Atspi.KeySynthType.SYM):raise AssertionError('Cannot press Enter')
    time.sleep(.15)

def native_chooser():
    # rfd's portal chooser runs as a separate application, so search the whole desktop.
    for _,n in walk(Atspi.get_desktop(0)):
        try:
            if n.get_role_name() in ('dialog','file chooser','frame') and n.get_name()=='Add file':return n
        except GLib.Error:pass

def chooser_dump(tag):
    # Diagnostic tree of the chooser only, so a failed step leaves evidence.
    dialog=native_chooser()
    if dialog is None:return
    lines=[]
    for depth,n in walk(dialog):
        try:lines.append('  '*depth+n.get_role_name()+': '+n.get_name()+(' [focused]' if n.get_state_set().contains(Atspi.StateType.FOCUSED) else ''))
        except GLib.Error:pass
    (a.evidence/(tag+'.chooser.txt')).write_text('\n'.join(lines)+'\n')

def select_button():
    # Re-resolve the chooser each time: a stale AT-SPI node from before Enter cannot take focus.
    dialog=native_chooser()
    if dialog is None:return None
    return next((n for _,n in walk(dialog) if n.get_name()=='Select' and n.get_n_actions()>0),None)

def choose_file(path):
    wait(native_chooser)
    # AT-SPI PRESS/PRESSRELEASE use X11 hardware keycodes, not keysyms.
    x=ctypes.CDLL('libX11.so.6')
    x.XOpenDisplay.restype=ctypes.c_void_p
    x.XKeysymToKeycode.argtypes=[ctypes.c_void_p,ctypes.c_ulong]
    x.XKeysymToKeycode.restype=ctypes.c_uint
    x.XCloseDisplay.argtypes=[ctypes.c_void_p]
    display=x.XOpenDisplay(None)
    if not display:raise AssertionError('Cannot open X display for chooser keys')
    try:
        ctrl=x.XKeysymToKeycode(display,0xffe3)
        letter=x.XKeysymToKeycode(display,ord('l'))
    finally:
        x.XCloseDisplay(display)
    if not ctrl or not letter:raise AssertionError('Cannot resolve chooser shortcut keys')
    if not Atspi.generate_keyboard_event(ctrl,'',Atspi.KeySynthType.PRESS):raise AssertionError('Cannot press Control')
    try:
        if not Atspi.generate_keyboard_event(letter,'',Atspi.KeySynthType.PRESSRELEASE):raise AssertionError('Cannot press L')
    finally:
        Atspi.generate_keyboard_event(ctrl,'',Atspi.KeySynthType.RELEASE)
    def focused_location():
        dialog=native_chooser()
        if dialog is None:return None
        for _,n in walk(dialog):
            if n.get_state_set().contains(Atspi.StateType.FOCUSED) and n.get_state_set().contains(Atspi.StateType.EDITABLE):return n
    try:wait(focused_location,seconds=5)
    except AssertionError:
        chooser_dump('chooser-no-location-entry');raise AssertionError('Ctrl+L did not focus chooser location')
    if not Atspi.generate_keyboard_event(0,str(path),Atspi.KeySynthType.STRING):raise AssertionError('Cannot type chooser path')
    if not Atspi.generate_keyboard_event(0xff0d,'',Atspi.KeySynthType.SYM):raise AssertionError('Cannot confirm chooser path')
    end=time.monotonic()+25
    while native_chooser() is not None:
        if time.monotonic()>end:
            chooser_dump('chooser-stuck');raise AssertionError('Native file chooser did not close')
        btn=select_button()
        if btn is None:
            time.sleep(.2);continue
        try:
            # Activate the Select action directly; keyboard Enter on the chooser list did not close it.
            if not btn.get_action_iface().do_action(0):time.sleep(.2);continue
        except GLib.Error:
            time.sleep(.2);continue
        time.sleep(.5)

def cancel_chooser(handle):
    # Escape closes the native chooser without a command; the draft's file rows must not change.
    rows=lambda:sorted(n.get_name() for _,n in walk(window) if n.get_name().endswith(' bytes'))
    before=rows()
    activate('Add file');wait(native_chooser)
    if not Atspi.generate_keyboard_event(0xff1b,'',Atspi.KeySynthType.SYM):raise AssertionError('Cannot press Escape')
    try:wait(lambda:native_chooser() is None,seconds=25)
    except AssertionError:
        chooser_dump('chooser-cancel-stuck');raise AssertionError('Escape did not close native chooser')
    refocus_app(handle)
    if rows()!=before:raise AssertionError('Cancelled chooser changed draft files')
    return before

def refocus_app(handle):
    # The closed chooser can leave X input focus elsewhere; return it to the app window.
    x=ctypes.CDLL('libX11.so.6');x.XOpenDisplay.restype=ctypes.c_void_p;x.XCloseDisplay.argtypes=[ctypes.c_void_p]
    x.XSetInputFocus.argtypes=[ctypes.c_void_p,ctypes.c_ulong,ctypes.c_int,ctypes.c_ulong];x.XFlush.argtypes=[ctypes.c_void_p]
    display=x.XOpenDisplay(None)
    if not display:raise AssertionError('Cannot open X display to refocus app')
    try:x.XSetInputFocus(display,handle,2,0);x.XFlush(display)
    finally:x.XCloseDisplay(display)

def extents(name):
    for _,n in walk(window):
        try:
            if n.get_name()==name:return n.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
        except GLib.Error:pass

def vertically_inside(name):
    frame=next(n for _,n in walk(window) if n.get_role()==Atspi.Role.FRAME)
    fb=frame.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
    hb=extents(name)
    return hb is not None and hb.y>=fb.y and hb.y+hb.height<=fb.y+fb.height

def reveal(name):
    # Scroll the named node into view; only vertical reachability is checked here.
    n=wait(lambda:next((x for _,x in walk(window) if x.get_name()==name),None))
    n.get_component_iface().scroll_to(Atspi.ScrollType.ANYWHERE)
    time.sleep(.4)
    return vertically_inside(name)

def reveal_prefix(prefix):
    # Scroll the first matching node into view; only vertical reachability is checked here.
    n=wait(lambda:next((x for _,x in walk(window) if ' '.join(x.get_name().split()).startswith(prefix)),None))
    n.get_component_iface().scroll_to(Atspi.ScrollType.ANYWHERE)
    time.sleep(.4)
    frame=next(x for _,x in walk(window) if x.get_role()==Atspi.Role.FRAME)
    fb=frame.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
    hb=n.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
    return hb.y>=fb.y and hb.y+hb.height<=fb.y+fb.height

def capture(tag):
    lines=[]
    for depth,n in walk(window):
        try:lines.append('  '*depth+n.get_role_name()+': '+n.get_name()+(' [focused]' if n.get_state_set().contains(Atspi.StateType.FOCUSED) else ''))
        except GLib.Error:pass
    (a.evidence/(tag+'.a11y.txt')).write_text('\n'.join(lines)+'\n')
    frame=next(n for _,n in walk(window) if n.get_role()==Atspi.Role.FRAME)
    bounds=frame.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
    display=os.environ['DISPLAY']+'+'+str(bounds.x)+','+str(bounds.y)
    size=str(bounds.width)+'x'+str(bounds.height)
    subprocess.run(['ffmpeg','-v','error','-y','-f','x11grab','-video_size',size,'-i',display,'-frames:v','1',str(a.evidence/(tag+'.png'))],check=True,timeout=15)

try:
    wait(lambda:urllib.request.urlopen(origin+'/assets/viewer.js',timeout=1).status==200)
    cmd('share-cli','enrol','--server',origin,'--code','-',input=code+'\n')
    app_log=(root/'app.log').open('w')
    app=subprocess.Popen([str(a.bin_dir/'linchpin-share')],env=env,stdout=app_log,stderr=app_log)
    window=wait(find_app)
    # The private X display has no window manager; explicitly give this app focus.
    x=ctypes.CDLL('libX11.so.6');x.XOpenDisplay.restype=ctypes.c_void_p
    display=x.XOpenDisplay(None)
    x.XDefaultRootWindow.argtypes=[ctypes.c_void_p];x.XDefaultRootWindow.restype=ctypes.c_ulong
    root_window=x.XDefaultRootWindow(display)
    root_ret=ctypes.c_ulong();parent=ctypes.c_ulong();children=ctypes.POINTER(ctypes.c_ulong)();count=ctypes.c_uint()
    x.XQueryTree.argtypes=[ctypes.c_void_p,ctypes.c_ulong,ctypes.POINTER(ctypes.c_ulong),ctypes.POINTER(ctypes.c_ulong),ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)),ctypes.POINTER(ctypes.c_uint)]
    x.XQueryTree(display,root_window,ctypes.byref(root_ret),ctypes.byref(parent),ctypes.byref(children),ctypes.byref(count))
    x.XFetchName.argtypes=[ctypes.c_void_p,ctypes.c_ulong,ctypes.POINTER(ctypes.c_char_p)]
    handle=None
    for i in range(count.value):
        name=ctypes.c_char_p()
        if x.XFetchName(display,children[i],ctypes.byref(name)) and name.value and b'Linchpin Share' in name.value:handle=children[i];break
    if handle is None:raise AssertionError('Native X window not found')
    x.XSetInputFocus.argtypes=[ctypes.c_void_p,ctypes.c_ulong,ctypes.c_int,ctypes.c_ulong]
    x.XResizeWindow.argtypes=[ctypes.c_void_p,ctypes.c_ulong,ctypes.c_uint,ctypes.c_uint]
    x.XFlush.argtypes=[ctypes.c_void_p]
    x.XSetInputFocus(display,handle,2,0);x.XResizeWindow(display,handle,1320,900);x.XFlush(display)
    wait(lambda:has('Note'))
    activate('Settings');activate('Device settings')
    wait(lambda:has('Enrolled with'));capture('native-light-device-settings')
    activate('Back to message');wait(lambda:has('Note'))
    type_into('Note',LONG_NOTE)
    source=root/'attachment.txt';source.write_bytes(b'Synthetic native attachment.\n')
    activate('Add file');choose_file(source);refocus_app(handle);wait(lambda:has('File snapshot added.'))
    cancelled_rows=cancel_chooser(handle)
    activate('Review message');wait(lambda:has('Review summary'));capture('native-light-review')
    # Original synthetic draft, matched native screenshots and accessibility trees.
    subprocess.run(['gsettings','set','org.gnome.desktop.interface','color-scheme','prefer-dark'],check=True,env=env)
    captures=[]
    measured={}
    for scale in [1.0,1.5]:
        subprocess.run(['gsettings','set','org.gnome.desktop.interface','text-scaling-factor',str(scale)],check=True,env=env)
        time.sleep(.5)
        for width,height in [(1600,1000),(1050,760),(390,650)]:
            x.XResizeWindow(display,handle,width,height);x.XFlush(display)
            def resized():
                frame=next(n for _,n in walk(window) if n.get_role()==Atspi.Role.FRAME)
                bounds=frame.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                return bounds.width==width and bounds.height==height
            wait(resized)
            time.sleep(.4)
            tag=('native-review-' if (width,height)==(390,650) else 'native-dark-')+str(width)+'x'+str(height)+'-scale-'+str(scale)
            if (width,height)==(390,650):
                # Move keyboard focus off the pane toggle so its tooltip does not cover review text; the toggle stays reachable.
                focus('Note',True)
                # Scroll the review heading into view so the paired capture shows it, not only the top.
                visible=reveal('Review summary')
                ext=extents('Review summary')
                measured[scale]=None if ext is None or not visible else ext.height
                # Review tail: SHA-256 row and final disclaimer must both be reachable by scrolling inside the frame.
                tail_sha=reveal_prefix('attachment.txt — 29 bytes SHA-256:')
                tail_disclaimer=reveal('Check this exact content and the enrolled server before uploading.')
                if not (tail_sha and tail_disclaimer):raise AssertionError('Review tail not reachable at %s scale %s'%(tag,scale))
                focus('Note',True)
                reveal('Check this exact content and the enrolled server before uploading.')
            capture(tag)
            captures.append({'tag':tag,'native_width':width,'native_height':height,'system_text_scale':scale})
    # Save evidence first so a failed probe still leaves records.
    (a.evidence/'viewports.json').write_text(json.dumps(captures,indent=2)+'\n')
    (a.evidence/'scale-bounds.json').write_text(json.dumps({'review_heading_height_by_text_scale':{str(k):v for k,v in measured.items()},'note':'AT-SPI bounds only; overflow needs manual screenshot inspection'},indent=2)+'\n')
    # Probe is reliable only if both measurements exist and 1.5 text is at least ~1.4x taller.
    if not measured.get(1.0) or not measured.get(1.5):raise AssertionError('Text-scale bounds probe unavailable')
    if measured[1.5]<measured[1.0]*1.4:raise AssertionError('Native 150% scale not measured: %s vs %s'%(measured[1.5],measured[1.0]))
    subprocess.run(['gsettings','set','org.gnome.desktop.interface','text-scaling-factor','1.0'],check=True,env=env)
    subprocess.run(['gsettings','set','org.gnome.desktop.interface','color-scheme','prefer-light'],check=True,env=env)
    x.XResizeWindow(display,handle,1320,900);x.XFlush(display)
    wait(lambda:named('Upload reviewed message'))
    activate('Upload reviewed message');wait(lambda:has('Share uploaded.'));capture('native-light-ready')
    activate('New message');wait(lambda:has('Discard uncopied link'));capture('native-light-link-guard');activate('Keep editing')
    activate('Copy link');wait(lambda:has('Link copied.'))
    Gtk.init([])
    clip=Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
    link=wait(lambda:clip.wait_for_text(),seconds=5)
    if link is None or '#1.' not in link:raise AssertionError('Native clipboard did not receive a link')
    activate('Copy password');wait(lambda:has('Password copied.'))
    password=wait(lambda:clip.wait_for_text(),seconds=5)
    if not password:raise AssertionError('Native clipboard did not receive a password')
    out=root/'received';out.mkdir()
    note=cmd('share-cli','open','-','--out',out,'--password-prompt',input=link+'\n'+password+'\n')
    if note.strip()!=LONG_NOTE:raise AssertionError('Native note did not round trip')
    if (out/'attachment.txt').read_bytes()!=source.read_bytes():raise AssertionError('Native file did not round trip')
    activate('Refresh shares');wait(lambda:has('Opened at'))
    subprocess.run(['gsettings','set','org.gnome.desktop.interface','color-scheme','prefer-dark'],check=True,env=env)
    subprocess.run(['gsettings','set','org.gnome.desktop.interface','text-scaling-factor','1.5'],check=True,env=env)
    x.XResizeWindow(display,handle,520,820);x.XFlush(display)
    wait(lambda:named('Expand My shares'))
    activate('Expand My shares');wait(lambda:has('Opened at'));capture('native-dark-narrow-receipts')
    activate('Back to message');wait(lambda:has('Copy link'))
    activate('Message actions');activate('Settings')
    wait(lambda:has('Device'));capture('native-dark-narrow-device-settings')
    activate('Back to message');wait(lambda:has('Copy link'))
    (a.evidence/'results.json').write_text(json.dumps({'native_atspi_assisted_round_trip':True,'chooser_selection':'AT-SPI accessibility action (Select do_action) with X11 keycode Ctrl+L path entry; keyboard-only not qualified','chooser_cancel_probe':'Escape closed chooser; draft file rows unchanged: %s'%cancelled_rows,'clipboard_link_and_password':True,'read_receipt':True,'uncopied_link_guard':True,'limits':['AT-SPI-assisted, not keyboard-only: chooser selection used accessibility actions and direct focus','AT-SPI inspection is not a human screen-reader pass','physical low-end phone not tested']},indent=2)+'\n')
    print('Native Linux AT-SPI-assisted clipboard/receipt acceptance passed; chooser selection is not keyboard-only.')
finally:
    if app is not None:
        app_log.flush()
        (a.evidence/'native-app.log').write_text((root/'app.log').read_text())
        try:
            (a.evidence/'native-desktop-tree.txt').write_text('\n'.join('  '*depth+n.get_role_name()+': '+n.get_name() for depth,n in walk(Atspi.get_desktop(0))))
        except GLib.Error:pass
    for proc in [app,server]:
        if proc is not None:
            proc.terminate()
            try:proc.wait(timeout=10)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()
    log.close()
