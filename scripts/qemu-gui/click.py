#!/usr/bin/env python3
"""Absolute left-click via QMP on a usb-tablet: click.py QMP_SOCKET X Y (1280x800 screen)."""
import socket,json,sys,time
x,y=int(sys.argv[2]),int(sys.argv[3])
s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);f=s.makefile('rw')
f.readline()
def c(cmd,args=None):
  f.write(json.dumps({"execute":cmd,**({"arguments":args} if args else {})})+"\n");f.flush();return f.readline()
c("qmp_capabilities")
ax=lambda a,v:{"type":"abs","data":{"axis":a,"value":v}}
c("input-send-event",{"events":[ax("x",x*32767//1280),ax("y",y*32767//800)]});time.sleep(.2)
for d in (True,False):
  c("input-send-event",{"events":[{"type":"btn","data":{"button":"left","down":d}}]});time.sleep(.1)
