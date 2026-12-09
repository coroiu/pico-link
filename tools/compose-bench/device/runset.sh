#!/bin/zsh
# usage: runset.sh <tag> <name>...   (name = uf2 basename without .uf2)
tag=$1; shift
for n in "$@"; do
  ./flash.sh uf2/$n.uf2 || exit 1
  sleep 6
  python3 measure.py caps/$n-$tag.log || exit 1
done
