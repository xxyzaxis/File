#!/usr/bin/env bash
set -uo pipefail
cd "$(dirname "$0")/.."
adb install -r -g android/app/build/outputs/apk/debug/app-debug.apk || exit 1
adb install -r android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk || exit 1
adb shell appops set app.foldwick MANAGE_EXTERNAL_STORAGE allow
adb shell am instrument -w app.foldwick.test/androidx.test.runner.AndroidJUnitRunner | tee shots/tests.txt
adb pull /sdcard/foldwick-storage.png shots/
adb pull /sdcard/foldwick-folder.png shots/
grep -q '^OK (' shots/tests.txt || { adb logcat -d -t 400 '*:E' > shots/log.txt; exit 1; }
adb uninstall app.foldwick
adb install -r -g out/foldwick-android.apk || exit 1
adb shell am start -W -n app.foldwick/.MainActivity
sleep 6
adb exec-out screencap -p > shots/release.png
adb shell pidof app.foldwick
