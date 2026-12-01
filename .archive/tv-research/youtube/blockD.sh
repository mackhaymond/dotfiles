#!/bin/zsh
cd ${0:A:h}
echo "== D1: yt.py play cold (launch, mediaType=video)"; python3 -I yt.py play 192.168.3.19 yt:vWSz5PEqd7A --compact
echo "== D2: yt.py play warm live (input, mediaType=live)"; python3 -I yt.py play 192.168.3.19 yt:ROboUHfPUrU --live --compact
echo "== D3: yt.py play warm VOD over live (input)"; python3 -I yt.py play 192.168.3.19 yt:E-8sKfPk66c --compact
echo "== restore"; ~/.local/bin/tv --json b
