#!/system/bin/sh
PATH=/system/bin:/system/xbin

if [ "$(id -u)" != 0 ]; then
    exit 40
fi
if [ ! -r /data/user/0/com.tencent.mobileqq ] && [ ! -r /data/user/0/com.tencent.mm ]; then
    exit 41
fi

emit() {
    stats=$(stat -c '%Y %s' "$2") || return
    printf '%s %s %s %s\n' "$1" "$2" "$3" "$stats"
}

for dir in /data/user/0/com.tencent.mobileqq/databases/nt_db/nt_qq_*; do
    [ -f "$dir/nt_msg.db" ] || continue
    for channel in "$dir"/gpro_v1-6_u_*.db; do
        [ -f "$channel" ] || continue
        uid=${channel##*/gpro_v1-6_}
        uid=${uid%.db}
        uid_hash=$(printf '%s' "$uid" | md5sum)
        path_hash=$(printf '%snt_kernel' "${uid_hash%% *}" | md5sum)
        if [ "${dir##*/}" = "nt_qq_${path_hash%% *}" ]; then
            emit qq "$dir/nt_msg.db" "$uid"
            break
        fi
    done
done

# Only the account number in the ordinary settings file is needed. Do not read auth preferences.
wechat=/data/user/0/com.tencent.mm
settings="$wechat/shared_prefs/system_config_prefs.xml"
if [ -r "$settings" ]; then
    uin=$(sed -n 's/.*<int name="default_uin" value="\(-\{0,1\}[0-9][0-9]*\)".*/\1/p' "$settings")
    if [ -n "$uin" ]; then
        path_hash=$(printf 'mm%s' "$uin" | md5sum)
        db="$wechat/MicroMsg/${path_hash%% *}/EnMicroMsg.db"
        [ ! -f "$db" ] || emit wechat "$db" "$uin"
    fi
fi
exit 0
