#!/usr/bin/env bash
set -euo pipefail

echo "=== Apple Music for Linux — Live Memory Breakdown (PSS & RSS) ==="
printf "  %-7s | %8s | %8s | %-18s | %s\n" "PID" "PSS (MB)" "RSS (MB)" "PROCESS" "ROLE"
echo "-----------------------------------------------------------------------"

total_pss_kb=0
total_rss_kb=0
count=0

while read -r pid rss_kb comm args; do
    pss_kb=$rss_kb
    if [ -r "/proc/$pid/smaps_rollup" ]; then
        parsed_pss=$(awk '/^Pss:/ {print $2; exit}' "/proc/$pid/smaps_rollup" 2>/dev/null || true)
        if [ -n "$parsed_pss" ]; then
            pss_kb=$parsed_pss
        fi
    fi

    role="main/daemon"
    case "$args" in
        *--type=renderer*) role="renderer (MusicKit)" ;;
        *--type=utility*network*) role="network service" ;;
        *--type=utility*audio*) role="audio service" ;;
        *--type=utility*cdm*|*widevine*) role="Widevine CDM" ;;
        *--type=utility*) role="utility" ;;
        *--type=gpu*) role="gpu (disabled)" ;;
        *worker.js*) role="electron browser" ;;
        *apple-music-daemon*) role="Rust daemon" ;;
    esac

    pss_mb=$(awk -v k="$pss_kb" 'BEGIN {printf "%.1f", k/1024}')
    rss_mb=$(awk -v k="$rss_kb" 'BEGIN {printf "%.1f", k/1024}')
    printf "  %-7s | %8s | %8s | %-18s | %s\n" "$pid" "$pss_mb" "$rss_mb" "$comm" "$role"

    total_pss_kb=$((total_pss_kb + pss_kb))
    total_rss_kb=$((total_rss_kb + rss_kb))
    count=$((count + 1))
done < <(ps -eo pid,rss,comm,args --no-headers | awk '/apple-music-daemon|apple-music-for-linux\/shell|apple-music-ui|apple-music-linux|am-tui/ && !/awk|check-ram|verify-phase1/')

echo "-----------------------------------------------------------------------"
awk -v c="$count" -v p="$total_pss_kb" -v r="$total_rss_kb" 'BEGIN {
    printf "  Processes: %d | TRUE UNIQUE RAM (PSS): %.1f MB | Raw Sum RSS: %.1f MB\n", c, p/1024, r/1024
}'
