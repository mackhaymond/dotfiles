#!/bin/zsh
cd ${0:A:h}
PL=PLGaYlBJIOoa-QPw6EVE9O8v_gOai_zk1-
echo "== C1: cold launch contentId=<playlist id>"
python3 -I ecp.py "post:launch/837?contentId=$PL" poll:18
echo "== C2: input contentId=<channel UC id>"
python3 -I ecp.py "post:input/837?contentId=UCIALMKvObZNtJ6AmdCLP7Lg" watch:7
echo "== C3: input contentId=<video>&list=<playlist>"
python3 -I ecp.py "post:input/837?contentId=vWSz5PEqd7A&list=$PL&mediaType=video" poll:8
echo "== restore"; ~/.local/bin/tv --json b
