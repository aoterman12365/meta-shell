{
  lib,
  rustPlatform,
  pkg-config,
  makeWrapper,
  wayland,
  libxkbcommon,
  fontconfig,
  freetype,
  libGL,
  vulkan-loader,
  dejavu_fonts,
}:

rustPlatform.buildRustPackage {
  pname = "meta-shell";
  version = "0.4.0";

  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    makeWrapper
  ];
  buildInputs = [
    wayland
    libxkbcommon
    fontconfig
    freetype
  ];

  preCheck = ''
    export FONTCONFIG_FILE="$PWD/meta-shell-fonts.conf"
    cat > "$FONTCONFIG_FILE" <<EOF
    <?xml version="1.0"?>
    <!DOCTYPE fontconfig SYSTEM "fonts.dtd">
    <fontconfig>
      <dir>${dejavu_fonts}/share/fonts</dir>
    </fontconfig>
    EOF
  '';

  postFixup = ''
    wrapProgram $out/bin/meta-shell \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [
        libGL
        vulkan-loader
        wayland
        libxkbcommon
      ]}
  '';

  meta = {
    description = "Slint-based frontend for meta-shell's semantic data daemons";
    homepage = "https://github.com/aoterman12365/meta-shell";
    license = lib.licenses.gpl3Only;
    platforms = lib.platforms.linux;
    mainProgram = "meta-shell";
  };
}
