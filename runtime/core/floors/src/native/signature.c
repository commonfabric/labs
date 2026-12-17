/* Prepare one ML-DSA-65 signature and a public-only OpenSSL verification key. */

#include <openssl/evp.h>

EVP_PKEY *floor_sign(const unsigned char message[256], unsigned char signature[3309]) {
    EVP_PKEY *signer = EVP_PKEY_Q_keygen(NULL, NULL, "ML-DSA-65");
    EVP_MD_CTX *ctx = EVP_MD_CTX_new();
    EVP_PKEY *verifier = NULL;
    unsigned char public_key[1952];
    size_t key_len = sizeof(public_key);
    size_t sig_len = 3309;
    if (signer && ctx &&
        EVP_DigestSignInit(ctx, NULL, NULL, NULL, signer) == 1 &&
        EVP_DigestSign(ctx, signature, &sig_len, message, 256) == 1 &&
        sig_len == 3309 &&
        EVP_PKEY_get_raw_public_key(signer, public_key, &key_len) == 1 &&
        key_len == sizeof(public_key)) {
        verifier = EVP_PKEY_new_raw_public_key_ex(NULL, "ML-DSA-65", NULL, public_key, key_len);
    }
    EVP_MD_CTX_free(ctx);
    EVP_PKEY_free(signer);
    return verifier;
}

int floor_verify(EVP_PKEY *key, const unsigned char message[256], const unsigned char signature[3309]) {
    EVP_MD_CTX *ctx = EVP_MD_CTX_new();
    int result = -1;
    if (ctx && EVP_DigestVerifyInit(ctx, NULL, NULL, NULL, key) == 1)
        result = EVP_DigestVerify(ctx, signature, 3309, message, 256);
    EVP_MD_CTX_free(ctx);
    return result;
}
