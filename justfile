# Run the desktop app (bitcoin mainnet).
desktop:
    cargo run

# Run the desktop app built for mutinynet, which only uses signet federations.
desktop-mutinynet:
    cargo run --features mutinynet

# Signed release APK in android/app/build/outputs/apk/<network>/release (uses the shared signing key when present).
# The network is `mainnet` (the default) or `mutinynet`.
apk network="mainnet":
    #!/usr/bin/env bash
    set -euo pipefail

    export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/opt/android-sdk}}"
    export ANDROID_SDK_ROOT="$ANDROID_HOME"
    export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/27.2.12479018}"

    case "{{network}}" in
        mainnet) flavor=Mainnet ;;
        mutinynet) flavor=Mutinynet ;;
        *) echo "unknown network: {{network}} (use mainnet or mutinynet)" >&2; exit 1 ;;
    esac
    ./android/gradlew -p android ":app:assemble${flavor}Release"

# Build the Android library only, to check that it compiles for Android.
android-lib:
    #!/usr/bin/env bash
    set -euo pipefail
    export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/opt/android-sdk}}"
    export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/27.2.12479018}"
    # aws-lc-sys (through iroh's TLS) looks for the NDK here; mundy (Freya) for android.jar.
    export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME" ANDROID_NDK="$ANDROID_NDK_HOME"
    export ANDROID_JAR="$ANDROID_HOME/platforms/android-36/android.jar"
    cargo ndk -t arm64-v8a --platform 26 --link-libcxx-shared -o android/app/src/main/jniLibs build --lib --release

# Build the Android app and install it on every connected adb device.
# The network is `mainnet` (the default) or `mutinynet`.
android network="mainnet":
    #!/usr/bin/env bash
    set -euo pipefail

    export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/opt/android-sdk}}"
    export ANDROID_SDK_ROOT="$ANDROID_HOME"
    export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/27.2.12479018}"
    export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME" ANDROID_NDK="$ANDROID_NDK_HOME"

    rustup target add aarch64-linux-android x86_64-linux-android

    case "{{network}}" in
        mainnet) flavor=Mainnet ;;
        mutinynet) flavor=Mutinynet ;;
        *) echo "unknown network: {{network}} (use mainnet or mutinynet)" >&2; exit 1 ;;
    esac
    ./android/gradlew -p android ":app:assemble${flavor}Debug"

    apk="android/app/build/outputs/apk/${flavor,,}/debug/app-${flavor,,}-debug.apk"
    if [[ ! -f "$apk" ]]; then
        echo "APK not found: $apk" >&2
        exit 1
    fi

    mapfile -t devices < <(adb devices | awk 'NR > 1 && $2 == "device" { print $1 }')
    if (( ${#devices[@]} == 0 )); then
        echo "No connected adb devices." >&2
        exit 1
    fi

    failed=0
    for serial in "${devices[@]}"; do
        echo "Installing on $serial"
        if ! adb -s "$serial" install -r "$apk"; then
            failed=1
        fi
    done
    exit "$failed"

# --- Packages (each on its own OS; see the README) ---

# portable app folder in dist/stage/portable/fedcash (Linux; also the root the .deb and .rpm install)
portable:
    packaging/linux/stage.sh

# .deb in dist/
deb: portable
    packaging/linux/deb.sh

# .rpm in dist/
rpm: portable
    packaging/linux/rpm.sh

# .AppImage in dist/
appimage: portable
    packaging/linux/appimage.sh

# .msi and the portable folder dist\fedcash (Windows, needs WiX 3)
msi:
    powershell -NoProfile -File packaging/windows/msi.ps1

# .dmg in dist/ (macOS)
dmg:
    packaging/macos/dmg.sh
