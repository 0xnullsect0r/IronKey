#!/usr/bin/env python3
"""Type a string into the VM via HMP sendkey: sendstr.py MONITOR_SOCKET TEXT [noret]."""
import socket,sys,time
m={' ':'spc','\n':'ret','-':'minus','=':'equal','/':'slash','.':'dot',',':'comma',';':'semicolon',"'":'apostrophe','\\':'backslash','[':'bracket_left',']':'bracket_right','`':'grave_accent'}
sh={'|':'backslash','>':'dot','<':'comma','_':'minus','+':'equal',':':'semicolon','"':'apostrophe','&':'7','*':'8','$':'4','!':'1','@':'2','#':'3','(':'9',')':'0','~':'grave_accent','?':'slash','{':'bracket_left','}':'bracket_right','^':'6','%':'5'}
s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);time.sleep(.3);s.recv(4096)
def k(x): s.send(('sendkey %s\n'%x).encode());time.sleep(.05)
for c in sys.argv[2]:
  if c in m:k(m[c])
  elif c in sh:k('shift-'+sh[c])
  elif c.isupper():k('shift-'+c.lower())
  else:k(c)
len(sys.argv)<4 and k('ret')
