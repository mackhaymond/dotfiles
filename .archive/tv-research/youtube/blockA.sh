#!/bin/zsh
cd ${0:A:h}
echo "== A: cold launch VOD (mediaType omitted), then warm launch live mediaType=live"
python3 -I ecp.py snap 'post:launch/837?contentId=vWSz5PEqd7A' poll:22 'post:launch/837?contentId=ROboUHfPUrU&mediaType=live' poll:14
echo "== restore"; ~/.local/bin/tv --json b
