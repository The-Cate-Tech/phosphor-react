#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
"""Drives the real Phosphor React window over D-Bus. Usage: scen.py BINARY"""
import subprocess as sp, os, sys, time, shutil, json, signal, glob, pathlib
BIN=sys.argv[1]; only=sys.argv[2:] 
H=pathlib.Path('/tmp/rthome'); shutil.rmtree(H,ignore_errors=True); H.mkdir()
os.environ.update(HOME=str(H),XDG_CONFIG_HOME=str(H/'.config'),XDG_CACHE_HOME=str(H/'.cache'),XDG_DATA_HOME=str(H/'.local/share'))
CFG=H/'.config/phosphor-react/config.toml'; OUT=H/'rec'
ID='io.github.the_cate_tech.PhosphorReact'; P='/'+ID.replace('.','/')
res=[]
def ok(n,c,extra=''): res.append(c); print(('ok   ' if c else 'FAIL ')+n,extra,flush=True)
def cfg(**k):
    CFG.parent.mkdir(parents=True,exist_ok=True)
    k.setdefault('output_dir',str(OUT)); k.setdefault('quality','compact')
    CFG.write_text(''.join(f'{a} = {json.dumps(b)}\n' for a,b in k.items()))
def reset(): shutil.rmtree(OUT,ignore_errors=True); shutil.rmtree(CFG.parent,ignore_errors=True)
def run(env={}):
    log=open(H/'log','w'); p=sp.Popen([BIN],stdout=log,stderr=log,env={**os.environ,**env})
    for _ in range(60):
        if sp.run(['gdbus','call','--session','--dest',ID,'--object-path',P,'--method','org.gtk.Actions.List'],capture_output=True).returncode==0: break
        time.sleep(.25)
    time.sleep(3); return p
def act(n):
    r=sp.run(['gdbus','call','--session','--dest',ID,'--object-path',P,'--method','org.gtk.Actions.Activate',n,'[]','{}'],capture_output=True,text=True,timeout=20)
    if r.returncode: print('   act',n,r.stderr.strip()[:200])
def log(): return (H/'log').read_text()
def files(e='mkv'): return sorted(glob.glob(f'{OUT}/*.{e}'))
def probe(f):
    r=sp.run(['ffprobe','-v','error','-show_entries','format=duration:stream=codec_type,codec_name,duration','-of','json',f],capture_output=True,text=True)
    d=json.loads(r.stdout or '{}'); return float(d.get('format',{}).get('duration',0) or 0),[s['codec_type'] for s in d.get('streams',[])],r.stderr.strip()[:150]
def vol(f):
    r=sp.run(['ffmpeg','-hide_banner','-i',f,'-map','0:a:0','-af','volumedetect','-f','null','-'],capture_output=True,text=True).stderr
    return float(next((l.split('max_volume:')[1].split()[0] for l in r.splitlines() if 'max_volume' in l),-99))
def wait(p,s):
    try: p.wait(s); return True
    except sp.TimeoutExpired: return False
def end(p):
    if p.poll() is None: act('quit'); wait(p,8) or p.kill()
    p.wait()
FAKE={'PHOSPHOR_REACT_FAKE_SOURCES':'1'}
def pa(*a): return sp.run(['pactl',*a],capture_output=True,text=True).stdout.strip()

def s_record():
    reset(); cfg(); p=run(); act('record'); time.sleep(6); act('record'); time.sleep(4)
    f=files(); ok('record: one file',len(f)==1,f)
    if f:
        d,st,e=probe(f[0]); ok('record: video+audio, finalised',sorted(st)==['audio','video'] and d>2,(d,st,e))
        ok('record: Phosphor Mic tone is in it',vol(f[0])>-40,vol(f[0]))
    ok('record: app still alive',p.poll() is None); end(p)
    c=CFG.read_text(); ok('record: settings say auto, not a device','mic_choice = "auto"' in c)
    ok('no GTK/GStreamer complaints',not [l for l in log().splitlines() if 'CRITICAL' in l or 'panicked' in l],[l for l in log().splitlines() if 'CRITICAL' in l or 'WARN' in l.upper()][:4])
def s_nomic():
    reset(); cfg(mic_choice='none',desktop_audio=False); p=run()
    pa('load-module','module-null-sink','media.class=Audio/Source/Virtual','sink_name=late_mic','channel_map=stereo'); time.sleep(2)
    act('record'); time.sleep(4); act('record'); time.sleep(3)
    f=files(); st=probe(f[0])[1] if f else None; ok('mic None stays None after a mic is plugged in',st==['video'],st); end(p)
    ok('mic None survives a restart','mic_choice = "none"' in CFG.read_text())
def s_close():
    reset(); cfg(also_mp4=True,mov_master=True); p=run(FAKE); act('record'); time.sleep(6); act('quit')
    ok('close while recording: exits by itself',wait(p,60)); 
    m,v,k=files('mp4'),files('mov'),files('mkv'); ok('close: MP4 and MOV made, MKV replaced',(len(m),len(v),len(k))==(1,1,0),(m,v,k))
    for f in m+v: d,st,e=probe(f); ok('close: '+f[-3:]+' plays',d>2 and sorted(st)==['audio','video'],(d,st,e))
    ok('close: no scratch files left',not glob.glob(f'{OUT}/*.tmp')); end(p)
def s_kill():
    reset(); cfg(); p=run(FAKE); act('record'); time.sleep(7); p.kill(); p.wait(); f=files()
    n=sp.run(['ffprobe','-v','error','-count_packets','-select_streams','v','-show_entries','stream=nb_read_packets','-of','csv=p=0',f[0]],capture_output=True,text=True).stdout.strip() if f else '0'
    ok('killed mid-recording: file still readable',int(n.strip(',') or 0)>20,n)
def s_twice():
    reset(); cfg(); p=run(FAKE); q=sp.Popen([BIN],env={**os.environ,**FAKE},stdout=sp.DEVNULL,stderr=sp.DEVNULL); ok('second start hands over and exits',wait(q,8)); 
    r=sp.run(['gdbus','introspect','--session','--dest',ID,'--object-path',P+'/window','--recurse'],capture_output=True,text=True).stdout
    n=r.count('node '+P+'/window/'); ok('second start: still one window',n==1,n); q.poll() is None and q.kill(); end(p)
def s_tests():
    reset(); cfg(); p=run(FAKE); T=H/'.cache/phosphor-react/test-take.mkv'
    act('test'); time.sleep(5); act('test'); time.sleep(2.5); act('test'); time.sleep(2)   # stop early, skip playback
    act('test'); t0=time.time(); time.sleep(1); last=-1; 
    while time.time()-t0<16:                      # grows only while the take is running
        s=T.stat().st_size if T.exists() else -1
        if s>last: last=s; tg=time.time()
        time.sleep(.25)
    ok('second test take gets its full 10 s',tg-t0>9,round(tg-t0,1)); time.sleep(12); ok('test file deleted',not T.exists()); ok('tests: app alive',p.poll() is None)
    act('test'); time.sleep(3); act('quit'); ok('quit during a test',wait(p,8)); ok('quit during a test leaves no file',not T.exists()); end(p)
def s_badcfg():
    reset(); CFG.parent.mkdir(parents=True); CFG.write_text('fps = 30\n[[lenses]]\nname = "My Sirui\n'); p=run(FAKE); end(p)
    k=CFG.with_suffix('.toml.broken'); ok('damaged settings are kept, not wiped',k.exists() and 'My Sirui' in k.read_text(),os.listdir(CFG.parent))
def s_unplugged():
    reset(); cfg(camera_path='/dev/video7',camera_name='Cam Link'); p=run(); act('record'); time.sleep(4); act('record'); time.sleep(3)
    ok('camera unplugged: recording still works',len(files())==1 and probe(files()[0])[0]>1); end(p)
    ok('camera unplugged: choice remembered','Cam Link' in CFG.read_text())
def s_nosound():
    reset(); cfg(); p=run({'PULSE_SERVER':'unix:/nonexistent'}); act('record'); time.sleep(4)
    ok('no sound server: refuses a silent take, leaves no file',files()==[] and p.poll() is None,files()); end(p)
    reset(); cfg(mic_choice='none',desktop_audio=False); p=run({'PULSE_SERVER':'unix:/nonexistent'}); act('record'); time.sleep(5); act('record'); time.sleep(3)
    f=files(); ok('no sound server, sound turned off: records video',len(f)==1 and probe(f[0])[0]>2,f and probe(f[0])); end(p)
def s_sounddies():
    reset(); cfg(); p=run(); act('record'); time.sleep(5); sp.run(['pkill','-9','pipewire-pulse']); time.sleep(5); act('record'); time.sleep(3)
    f=files(); d=probe(f[0]) if f else None; ok('sound dies mid-recording: the take carries on and closes',bool(d) and d[0]>8 and 'video' in d[1],d)
    time.sleep(8); act('record'); time.sleep(4); act('record'); time.sleep(3); ok('...and it can record again',len(files())==2,files()); end(p)
def s_full():
    reset(); OUT.mkdir(); m=sp.run(['mount','-t','tmpfs','-o','size=304m','tmpfs',str(OUT)]).returncode
    cfg(quality='high'); p=run(FAKE); act('record'); time.sleep(45); f=files(); d=probe(f[0]) if f else (0,[],'')
    st=os.statvfs(OUT); a=f and os.path.getsize(f[0]); time.sleep(4); ok('disk nearly full: stops by itself, file closed',m==0 and d[0]>1 and a==os.path.getsize(f[0]),(d,a,st.f_bavail*st.f_bsize//2**20))
    ok('disk nearly full: app alive',p.poll() is None); end(p); sp.run(['umount',str(OUT)])
def codec(f): return sp.run(['ffprobe','-v','error','-select_streams','v','-show_entries','stream=codec_name','-of','csv=p=0',f],capture_output=True,text=True).stdout.strip()
ONLYVP8={**FAKE,'PHOSPHOR_REACT_HIDE_ENCODERS':'nvh264enc,nvcudah264enc,vah264enc,vaapih264enc,x264enc,openh264enc,nvav1enc,nvcudaav1enc,vaav1enc,svtav1enc,rav1enc,av1enc'}
def laptop(nvidia='nouveau'):
    """A made-up /sys: AMD built-in graphics and an RTX 4060, as in the report that led to 0.1.2."""
    d=H/'sys/bus/pci/devices'; shutil.rmtree(H/'sys',ignore_errors=True)
    for slot,vendor,dev,drv in [('0000:01:00.0','0x10de','0x28e0',nvidia),('0000:65:00.0','0x1002','0x1681','amdgpu')]:
        (d/slot).mkdir(parents=True); (d/slot/'class').write_text('0x030000\n'); (d/slot/'vendor').write_text(vendor+'\n'); (d/slot/'device').write_text(dev+'\n')
        if drv: os.symlink('../../../../bus/pci/drivers/'+drv,d/slot/'driver')
    return {'PHOSPHOR_REACT_SYS':str(H/'sys')}
def s_vp8():
    reset(); cfg(also_mp4=True,mov_master=True); p=run(ONLYVP8); act('record'); time.sleep(6); act('record'); time.sleep(5)
    f=files(); ok('no H.264 or AV1 encoder: Record still records',len(f)==1 and probe(f[0])[0]>3,f and probe(f[0]))
    ok('...as VP8, with sound',bool(f) and codec(f[0])=='vp8' and 'audio' in probe(f[0])[1],f and codec(f[0]))
    ok('...and no MP4 or MOV that could not hold it',files('mp4')==[] and files('mov')==[] and 'VP8' in (f[0] if f else ''),(files('mp4'),files('mov')))
    ok('...the settings are not switched to VP8 behind your back','vp8' not in CFG.read_text()); ok('...app alive',p.poll() is None)
    act('test'); time.sleep(5); act('test'); time.sleep(6); ok('...a test take plays back',p.poll() is None and 'panicked' not in log()); end(p)
def s_brokenenc():
    have=sp.run(['gst-inspect-1.0','x264enc'],capture_output=True).returncode==0
    if not have: print('skip brokenenc: needs an H.264 encoder on this PC to pretend it is broken'); return
    reset(); cfg(); p=run({**ONLYVP8,'PHOSPHOR_REACT_HIDE_ENCODERS':'svtav1enc,rav1enc,av1enc,nvh264enc,nvcudah264enc,vah264enc,vaapih264enc,openh264enc,nvav1enc,nvcudaav1enc,vaav1enc','PHOSPHOR_REACT_FAKE_BROKEN':'x264enc'})
    time.sleep(6); act('record'); time.sleep(5); act('record'); time.sleep(4); f=files()
    ok('an encoder that is installed but will not start is passed over',len(f)==1 and codec(f[0])=='vp8',f and codec(f[0])); end(p)
def s_hardware():
    env={**ONLYVP8,**laptop(),'PHOSPHOR_REACT_OS_RELEASE':str(H/'os')}; (H/'os').write_text('NAME="Rocky Linux"\nVERSION_ID="10.3"\nID="rocky"\nID_LIKE="rhel centos fedora"\n')
    d=sp.run([BIN,'--diagnostics'],capture_output=True,text=True,env={**os.environ,**env}).stdout
    ok('diagnostics name both graphics cards','GeForce RTX 4060' in d and 'Radeon 680M' in d and 'nouveau' in d,d[-600:])
    ok('...and say what would help','could do the recording' in d and 'gstreamer1-plugins-ugly' in d)
    reset(); cfg(); p=run(env); act('hardware'); time.sleep(3); ok('Recording hardware opens',p.poll() is None and 'CRITICAL' not in log() and 'panicked' not in log(),log()[-300:])
    act('record'); time.sleep(4); act('record'); time.sleep(4); ok('...and recording goes on working behind it',len(files())==1); end(p)
    d=sp.run([BIN,'--diagnostics'],capture_output=True,text=True,env={**os.environ,**FAKE,**laptop('nvidia')}).stdout
    ok('a laptop whose NVIDIA driver is loaded is not sent to install it','could do the recording' not in d,d[-400:])
S=[s_record,s_nomic,s_close,s_kill,s_twice,s_tests,s_badcfg,s_unplugged,s_nosound,s_sounddies,s_full,s_vp8,s_brokenenc,s_hardware]
for s in S:
    if only and s.__name__[2:] not in only: continue
    print('--',s.__name__[2:],flush=True)
    try: s()
    except Exception as e: ok(s.__name__+' crashed',False,repr(e))
    sp.run(['pkill','-9','-x','phosphor-react'])
print(f'\n{sum(res)}/{len(res)} passed'); sys.exit(not all(res))
