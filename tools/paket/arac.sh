# Sabit sürümlü araçları indirir; mac-linux ve win-linux betikleri kullanır (source ile).
# fetch <klasör> <ad> <adres> <sha256>: özeti tutmayan dosya açılmaz.
fetch() {
    local to=$1/$2
    [ -d "$to" ] && return
    echo "iniyor: $2"
    mkdir -p "$1"
    curl -fsSL --retry 3 -o "$to.indi" "$3"
    echo "$4  $to.indi" | sha256sum -c --quiet || { rm -f "$to.indi"; echo "HATA: $2 özeti tutmadı" >&2; exit 1; }
    rm -rf "$to.yeni" && mkdir "$to.yeni"
    tar -xf "$to.indi" -C "$to.yeni" --strip-components 1
    rm "$to.indi" && mv "$to.yeni" "$to"
}
