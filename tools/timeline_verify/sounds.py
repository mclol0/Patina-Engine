"""Synthesize the original mono bell, boot and latch cues for the Floodgate example."""
import math
from pathlib import Path
import random
import struct
import wave

OUT=Path(__file__).resolve().parents[2]/'testdata/timeline/audio'
RATE=22050


def bell(t,noise):
    return min(t/.008,1)*sum(weight*math.exp(-t*decay)*math.sin(math.tau*t*freq)
                              for freq,weight,decay in [(289,.38,2.7),(707,.16,3.8),(869,.09,4.2),(1265,.06,7.4)])


def step(t,noise):
    return min(t/.008,1)*math.exp(-23*t)*(.48*math.sin(math.tau*t*(96-40*t))+.29*noise)


def latch(t,noise):
    a=math.exp(-57*t)
    u=max(t-.12,0)
    b=math.exp(-44*u) if t>=.12 else 0
    return .45*a*(.65*math.sin(math.tau*620*t)+.35*noise)+.46*b*(.6*math.sin(math.tau*270*u)+.4*noise)


if __name__=='__main__':
    for name,duration,signal in [('gate-bell',1.2,bell),('stone-step',.28,step),('gate-latch',.42,latch)]:
        random_source=random.Random(701)
        samples=bytearray()
        for i in range(round(RATE*duration)):
            t=i/RATE
            value=signal(t,random_source.uniform(-1,1))*min((duration-t)/.025,1)
            samples.extend(struct.pack('<h',round(max(-1,min(1,value))*32767)))
        with wave.open(str(OUT/(name+'.wav')),'wb') as output:
            output.setparams((1,2,RATE,0,'NONE','not compressed'))
            output.writeframes(samples)
