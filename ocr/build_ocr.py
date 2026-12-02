"""Build the offline worker with CMake, Ninja and the MinGW-w64 x64 compiler."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
from urllib.request import Request, urlopen

HERE = Path(__file__).resolve().parent
LEPT = ('https://codeload.github.com/DanBloomberg/leptonica/tar.gz/13275a278eb55b5746e33f95fbf5a2c8f604b3ab',
        'e72242133adf678e8584081a506ca3a665c8f6f6de8c3fe7b47d1d5fcf9a4ce4')
TESS = ('https://codeload.github.com/tesseract-ocr/tesseract/tar.gz/4292f6890aa86ef64eba32090358f40f69dd6d28',
        '39c4bf5a786227d60177b5d347621ca8ba9939adcfa748346bbcc87239fbb22a')
DATA_BASE = 'https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/87416418657359cb625c412a48b6e1d6d41c29bd/'
MODELS = {
    'chi_sim': 'a5fcb6f0db1e1d6d8522f39db4e848f05984669172e584e8d76b6b3141e1f730',
    'eng': '7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2',
}

def fetch(file, url, expected):
    def matches(p):
        return p.is_file() and hashlib.sha256(p.read_bytes()).hexdigest() == expected
    if matches(file):
        return
    file.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=file.parent) as stage:
        candidate = Path(stage) / 'download'
        with urlopen(Request(url, headers={'User-Agent': 'QuietDesk-OCR-build'}), timeout=60) as response, candidate.open('wb') as fp:
            shutil.copyfileobj(response, fp)
        if not matches(candidate):
            raise RuntimeError('Unexpected SHA-256 for ' + url)
        candidate.replace(file)

def unpack(work, name, source):
    url, expected = source
    archive = work / 'downloads' / (name + '.tgz')
    fetch(archive, url, expected)
    dest = work / (name + '-' + expected[:12])
    if not dest.is_dir():
        with tempfile.TemporaryDirectory(dir=work) as stage, tarfile.open(archive, 'r:gz') as files:
            for member in files:
                # The hash-pinned Git archives contain source under one top-level directory.
                nameparts = Path(member.name).parts
                if not member.isfile() or len(nameparts) < 2:
                    continue
                target = Path(stage).joinpath(*nameparts[1:])
                if target.is_absolute() and Path(stage) not in target.resolve().parents:
                    raise RuntimeError('Invalid archive path')
                target.parent.mkdir(parents=True, exist_ok=True)
                with files.extractfile(member) as src, target.open('wb') as fp:
                    shutil.copyfileobj(src, fp)
            shutil.copytree(stage, dest)
    return dest

def run(args):
    subprocess.run([str(arg) for arg in args], check=True)

def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument('--build-dir', type=Path, default=HERE.parent / 'target' / 'ocr-build')
    args.add_argument('--output', type=Path, default=HERE / 'dist')
    args.add_argument('--jobs', type=int, default=4)
    args.add_argument('--native', action='store_true', help='Build a host test worker on macOS/Linux')
    options = args.parse_args()
    windows = os.name == 'nt' or not options.native
    work = options.build_dir.resolve(); work.mkdir(parents=True, exist_ok=True)
    output = options.output.resolve(); output.mkdir(parents=True, exist_ok=True)
    lept = unpack(work, 'leptonica', LEPT)
    tess = unpack(work, 'tesseract', TESS)
    family = 'win' if windows else 'native'
    install = work / ('install-' + family)
    common = ['-G', 'Ninja', '-DCMAKE_BUILD_TYPE=Release', '-DBUILD_SHARED_LIBS=OFF',
              '-DCMAKE_INSTALL_PREFIX=' + str(install)]
    cxx = os.environ.get('CXX', 'c++')
    if windows:
        prefix = '' if os.name == 'nt' else 'x86_64-w64-mingw32-'
        cxx = prefix + 'g++'
        toolchain = work / 'mingw64.cmake'
        toolchain.write_text('set(CMAKE_SYSTEM_NAME Windows)\nset(CMAKE_SYSTEM_PROCESSOR x86_64)\n'
                             f'set(CMAKE_C_COMPILER {prefix}gcc)\nset(CMAKE_CXX_COMPILER {cxx})\n'
                             f'set(CMAKE_RC_COMPILER {prefix}windres)\nset(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)\n'
                             'set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)\nset(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)\n'
                             'set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)\n', encoding='utf-8')
        common += ['-DCMAKE_TOOLCHAIN_FILE=' + str(toolchain)]
    build_lept = work / ('lept-' + family)
    build_tess = work / ('tess-' + family)
    opt = '-O2 -DNDEBUG -ffunction-sections -fdata-sections'
    # Compiler assertions occasionally retain __FILE__ even in a stripped PE.
    # Use stable source names instead of exposing a developer's installation paths.
    def map_path(path, name):
        return '"-ffile-prefix-map=' + path.as_posix() + '=' + name + '"'
    lept_flags = ' '.join([opt, map_path(lept, 'leptonica'), map_path(build_lept, 'leptonica-build')])
    tess_flags = ' '.join([opt, map_path(tess, 'tesseract'), map_path(build_tess, 'tesseract-build'),
                           map_path(install, 'ocr-dependencies')])
    os.environ.setdefault('SOURCE_DATE_EPOCH', '1743465600')
    jobs = str(max(1, options.jobs))
    run(['cmake', '-S', lept, '-B', build_lept, *common, '-DBUILD_PROG=OFF', '-DSW_BUILD=OFF',
         *(['-DCMAKE_C_FLAGS_RELEASE=' + lept_flags] if windows else []),
         *['-DENABLE_' + x + '=OFF' for x in ('ZLIB', 'PNG', 'GIF', 'JPEG', 'TIFF', 'WEBP', 'OPENJPEG')]])
    run(['cmake','--build', build_lept,'--parallel',jobs])
    run(['cmake','--install', build_lept])
    run(['cmake','-S',tess,'-B',build_tess,*common,'-DLeptonica_DIR='+str(install / 'lib/cmake/leptonica'),
         *(['-DLEPT_TIFF_RESULT=1','-DLEPT_TIFF_RESULT__TRYRUN_OUTPUT=', '-DCMAKE_CXX_FLAGS_RELEASE=' + tess_flags] if windows else []),
         '-DOPENMP_BUILD=OFF','-DDISABLE_CURL=ON','-DDISABLE_ARCHIVE=ON','-DDISABLE_TIFF=ON',
         '-DDISABLED_LEGACY_ENGINE=ON','-DGRAPHICS_DISABLED=ON','-DBUILD_TRAINING_TOOLS=OFF',
         '-DBUILD_TESTS=OFF','-DENABLE_NATIVE=OFF','-DENABLE_UNITY_BUILD=OFF','-DENABLE_NINJA_POOL=OFF'])
    run(['cmake','--build', build_tess,'--target','libtesseract','--parallel',jobs])
    tesslib = next(build_tess.glob('libtesseract*.a'))
    leptlib = next(x for x in (install / 'lib').glob('libleptonica*') if x.is_file() and x.read_bytes()[:8] == b'!<arch>\n')
    exe = output / ('OcrWorker.exe' if windows else 'OcrWorker')
    run([cxx, '-std=c++17','-O2','-DNDEBUG','-DTESS_STATIC', *(['-ffunction-sections','-fdata-sections'] if windows else []),
         '-I'+str(tess/'include'),'-I'+str(build_tess/'include'),'-I'+str(install/'include'),
         HERE/'worker.cpp',tesslib,leptlib,*(['-static','-s','-Wl,--gc-sections,--no-insert-timestamp','-lws2_32'] if windows else []),
         '-o',exe])
    for name,digest in MODELS.items():
        filename = name + '.traineddata'
        fetch(output / 'tessdata' / filename, DATA_BASE + filename, digest)
    print(f'Built {exe} and both offline language models.')

if __name__ == '__main__':
    main()
