#!/bin/bash
#
# setup_signing_cert.sh — 一次性生成并安装代码签名证书「SizeUp Rust Signing」
#
# 作用：
#   1. 用 openssl 生成自签名代码签名证书（CN = SizeUp Rust Signing）
#   2. 导入本机登录钥匙串，并设为代码签名信任
#   3. 导出 .p12 并 base64 编码，用于配置 GitHub Actions Secrets
#
# 用法：
#   ./scripts/setup_signing_cert.sh
#
# 生成后在脚本末尾会打印 GitHub Secrets 的配置命令：
#   MACOS_SIGNING_CERT_BASE64   <- cert.p12.b64 的内容
#   MACOS_SIGNING_CERT_PASSWORD <- 脚本生成的密码（或你传入的密码）
#
# 可选环境变量：
#   SIGN_P12_PASSWORD  指定 .p12 密码；不指定则随机生成
#   SIGN_KEYCHAIN      指定导入的钥匙串文件；默认 ~/Library/Keychains/login.keychain-db

set -euo pipefail

SIGN_IDENTITY="SizeUp Rust Signing"
KEYCHAIN="${SIGN_KEYCHAIN:-$HOME/Library/Keychains/login.keychain-db}"
OUT_DIR="${SIGN_OUT_DIR:-$HOME/.config/sizeup-rust/signing}"
P12_PASSWORD="${SIGN_P12_PASSWORD:-$(openssl rand -base64 18 | tr -dc 'A-Za-z0-9' | head -c 24)}"

export PATH="/usr/bin:/bin:/usr/sbin:/sbin:$PATH"

mkdir -p "$OUT_DIR"
chmod 700 "$OUT_DIR"

if security find-identity -v -p codesigning 2>/dev/null | grep -q "\"${SIGN_IDENTITY}\""; then
    echo "已存在证书：${SIGN_IDENTITY}，跳过生成。"
else
    echo "==> 生成自签名代码签名证书：${SIGN_IDENTITY}"
    OPENSSL_CONF="$OUT_DIR/openssl.cnf"
    cat > "$OPENSSL_CONF" <<'EOF'
[req]
distinguished_name = dn
x509_extensions = v3_code
prompt = no

[dn]
CN = SizeUp Rust Signing

[v3_code]
basicConstraints = CA:FALSE
keyUsage = digitalSignature
extendedKeyUsage = codeSigning
EOF

    openssl req -x509 -newkey rsa:2048 -nodes \
        -keyout "$OUT_DIR/key.pem" \
        -out "$OUT_DIR/cert.pem" \
        -days 3650 \
        -config "$OPENSSL_CONF" \
        -extensions v3_code >/dev/null 2>&1
    chmod 600 "$OUT_DIR/key.pem" "$OUT_DIR/cert.pem"

    echo "==> 导出 .p12：${OUT_DIR}/cert.p12"
    openssl pkcs12 -export \
        -out "$OUT_DIR/cert.p12" \
        -inkey "$OUT_DIR/key.pem" \
        -in "$OUT_DIR/cert.pem" \
        -name "$SIGN_IDENTITY" \
        -passout pass:"$P12_PASSWORD" >/dev/null 2>&1
    chmod 600 "$OUT_DIR/cert.p12"

    echo "==> 导入到登录钥匙串：${KEYCHAIN}"
    security import "$OUT_DIR/cert.p12" \
        -k "$KEYCHAIN" \
        -P "$P12_PASSWORD" \
        -T /usr/bin/codesign \
        -T /usr/bin/security >/dev/null

    echo "==> 设置证书信任（可能需要输入登录密码 / 管理员授权）"
    if security add-trusted-cert -r trustRoot -k "$KEYCHAIN" "$OUT_DIR/cert.pem" 2>/dev/null; then
        echo "    已设为始终信任"
    else
        echo "    ⚠️ 自动设置信任失败。请打开「钥匙串访问」，找到证书 '${SIGN_IDENTITY}'，"
        echo "       双击 → 信任 → 使用此证书时：始终信任。"
    fi

    echo "==> 允许 codesign 访问私钥（需要输入登录钥匙串密码）"
    if [ -t 0 ]; then
        read -r -s -p "登录钥匙串密码: " LOGIN_PW; echo
        if [ -n "$LOGIN_PW" ]; then
            security set-key-partition-list -S apple-tool:,apple:,codesign: \
                -s -k "$LOGIN_PW" "$KEYCHAIN" >/dev/null 2>&1 || \
                echo "    ⚠️ set-key-partition-list 失败，codesign 第一次签名时可能弹窗允许。"
        fi
    else
        echo "    （非交互终端，跳过；codesign 第一次签名时可能弹窗允许。）"
    fi
fi

echo "==> 校验"
if security find-identity -v -p codesigning 2>/dev/null | grep -q "\"${SIGN_IDENTITY}\""; then
    echo "✅ 已找到签名证书：${SIGN_IDENTITY}"
else
    echo "❌ 未在代码签名身份中找到 '${SIGN_IDENTITY}'，请手动检查钥匙串信任设置。"
    exit 1
fi

BASE64_FILE="$OUT_DIR/cert.p12.b64"
if [ -f "$OUT_DIR/cert.p12" ]; then
    base64 -i "$OUT_DIR/cert.p12" | tr -d '\n' > "$BASE64_FILE"
    chmod 600 "$BASE64_FILE"
fi

echo ""
echo "=================================================================="
echo "GitHub Actions Secrets 配置（仓库 Settings → Secrets → Actions）："
echo "  名称：MACOS_SIGNING_CERT_BASE64"
echo "  值  ：${BASE64_FILE} 的内容"
echo "  名称：MACOS_SIGNING_CERT_PASSWORD"
echo "  值  ：${P12_PASSWORD}"
echo ""
echo "如果已安装 gh 并登录，也可以直接运行："
echo "  gh secret set MACOS_SIGNING_CERT_BASE64 < \"${BASE64_FILE}\""
echo "  gh secret set MACOS_SIGNING_CERT_PASSWORD -b \"${P12_PASSWORD}\""
echo ""
echo "本地重新构建即可使用证书签名："
echo "  ./build_app.sh --install"
echo ""
echo "⚠️ 配置完 Secrets 后建议删除 ${BASE64_FILE} 和 ${OUT_DIR}/cert.p12。"
echo "=================================================================="
