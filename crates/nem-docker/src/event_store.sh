# Runs in the event store container: appends important Docker events to a file
# on its volume and drops the oldest ones. $FILTER, $KEEP and $SLACK come from
# the app. Ends with an error when the daemon closes the stream; Docker's
# restart policy starts it again and it resumes after the last saved event.
f=/data/events.jsonl
trap 'exit 0' TERM INT
rm -f "$f.tmp"
touch "$f" || exit 1
# A line cut short by a crash.
[ -z "$(tail -c 1 "$f")" ] || sed -i '$d' "$f"
last=$(tail -n 1 "$f")
since=$(printf '%s' "$last" | sed -n 's/.*"timeNano":\([0-9]\{10\}\)\([0-9]\{9\}\).*/\1.\2/p')
curl -gsSfN --unix-socket /docker.sock \
  "http://docker/events?since=${since:-1}&filters=$FILTER" | {
  n=$(wc -l < "$f")
  while IFS= read -r line; do
    [ -n "$line" ] && [ "$line" != "$last" ] || continue
    printf '%s\n' "$line" >> "$f" || continue
    n=$((n + 1))
    if [ "$n" -ge $((KEEP + SLACK)) ]; then
      tail -n "$KEEP" "$f" > "$f.tmp" && mv "$f.tmp" "$f" && n=$KEEP
    fi
  done
} &
wait $!
exit 1
