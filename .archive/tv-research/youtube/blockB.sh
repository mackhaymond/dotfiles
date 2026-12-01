#!/bin/zsh
cd ${0:A:h}
echo "== B: cold launch LIVE (mediaType omitted), then /input/837 VOD while running"
python3 -I ecp.py snap 'post:launch/837?contentId=rFZHOHl-L8A' poll:22 'post:input/837?contentId=vWSz5PEqd7A&mediaType=video' poll:12
echo "== restore"; ~/.local/bin/tv --json b
