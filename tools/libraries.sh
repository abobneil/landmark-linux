# Builds the libraries that the shell carries, from Debian's sources, for
# tools/debian-13.sh. The argument is the folder with the tree.
#
# They are built to be part of one program and without what it does not use.
# For eSpeak NG that is its own sound output, which would bring PulseAudio and
# X11 along. For ALSA it is everything but playing and the controls.
set -euo pipefail
shopt -s extglob
tree=$1
out=$tree/libraries
mkdir -p "$out" "$tree/work"
flags="-O2 -fPIE -ffunction-sections -fdata-sections -fstack-protector-strong -D_FORTIFY_SOURCE=3"

# Unpacks a source package with Debian's changes, as dpkg-source does.
unpack() {
    mkdir "$tree/work/$1"
    cd "$tree/work/$1"
    tar -xf "$tree/sources/$1"_*.orig.tar.@(gz|bz2|xz) --strip-components 1
    tar -xf "$tree/sources/$1"_*.debian.tar.xz
    grep -v '^ *\(#\|$\)' debian/patches/series | while read -r change _; do
        patch -p1 --quiet < "debian/patches/$change"
    done
    (cd "$tree/sources" && echo "$1"_*.dsc) >> "$out/versions"
}

unpack alsa-lib
./configure --quiet --enable-static --disable-shared \
    --with-pcm-plugins=plug,rate,route,linear,copy,null --with-ctl-plugins= \
    --disable-mixer --disable-rawmidi --disable-hwdep --disable-seq --disable-ucm \
    --disable-topology --disable-old-symbols --disable-python --without-libdl \
    CFLAGS="$flags"
make -s -j"$(nproc)" -C include
make -s -j"$(nproc)" -C src
cp src/.libs/libasound.a "$out/"
# The library prints its errors unless it gets another function for them.
echo 'void headland_no_message(const char *file, int line, const char *function,
    int error, const char *format, ...) {}' > no_message.c
gcc -c $flags no_message.c
ar rs "$out/libasound.a" no_message.o

unpack sonic
unpack espeak-ng
cd src/libespeak-ng
# Voices of other kinds, sound output and a queue of its own. The shell has the
# last two itself.
for part in ASYNC KLATT LIBPCAUDIO MBROLA SPEECHPLAYER; do
    echo "#define USE_$part 0"
done > config.h
echo '#define USE_LIBSONIC 1' >> config.h
echo '#define PATH_ESPEAK_DATA "voice"' >> config.h
echo '#define PACKAGE_VERSION "1"' >> config.h
rm event.c fifo.c espeak_command.c klatt.c sPlayer.c compilembrola.c mbrowrap.c synth_mbrola.c
# The shell holds the files of the voice. The two names that begin with headland
# are its functions, in place of fopen and of the library's own GetFileLength.
sed -i 's/^int GetFileLength(/int unused_length(/' common.c
# It looks for a locale on the computer, but knows letters without one.
sed -i 's/setlocale(LC_CTYPE, "C.UTF-8")/"C"/' speech.c
cp "$tree"/work/sonic/sonic.[ch] .
printf '%s\0' *.c ../ucd-tools/src/*.c | xargs -0 -P "$(nproc)" -n 1 gcc -c $flags -w -fwrapv \
    -DLIBESPEAK_NG_EXPORT=1 -Dfopen=headland_voice_open -DGetFileLength=headland_voice_length \
    -I. -I../include -I../include/compat -I../ucd-tools/src/include
ar rcs "$out/libespeak-ng.a" ./*.o

# What the voice for American English reads.
mkdir "$out/voice"
cd "$tree/root/usr/lib/x86_64-linux-gnu/espeak-ng-data"
cp phontab phonindex phondata intonations en_dict lang/gmw/en-US "$out/voice/"

# What the person hears when there is no voice: a recording of the voice.
mkdir "$tree/work/recording"
cd "$tree/work/recording"
mkdir -p voice/lang
cp "$out"/voice/{phontab,phonindex,phondata,intonations,en_dict} voice/
cp "$out/voice/en-US" voice/lang/en-us
cat > record.c << 'RECORD'
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <espeak-ng/speak_lib.h>

FILE *headland_voice_open(const char *path, const char *mode) { return fopen(path, mode); }
int headland_voice_length(const char *path) {
    struct stat about;
    if (stat(path, &about) != 0) return -errno;
    return S_ISDIR(about.st_mode) ? -EISDIR : (int)about.st_size;
}
static int write_samples(short *samples, int count, espeak_EVENT *events) {
    if (samples) fwrite(samples, sizeof *samples, count, stdout);
    return 0;
}
int main(int count, char **words) {
    if (count != 2 || espeak_Initialize(AUDIO_OUTPUT_SYNCHRONOUS, 0, "voice", 0) != 22050) return 1;
    espeak_SetSynthCallback(write_samples);
    return espeak_SetVoiceByName("en-us") ||
        espeak_Synth(words[1], strlen(words[1]) + 1, 0, POS_CHARACTER, 0, espeakCHARS_UTF8, NULL, NULL);
}
RECORD
gcc -static -O2 -I"$tree/work/espeak-ng/src/include" record.c "$out/libespeak-ng.a" -lm -o record
./record "Speech failed. Trying again." > "$out/speech-failed"
[ "$(stat -c %s "$out/speech-failed")" -gt 50000 ]
