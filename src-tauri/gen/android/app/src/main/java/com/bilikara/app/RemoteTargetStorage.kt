// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** LAN entries remain readable across upgrades. Public fragments contain a join credential. */
internal object RemoteTargetStorage {
  private const val alias = "bilikara.remote.invitation.v1"
  private const val prefix = "room-v1:"
  private const val algorithm = "AES/GCM/NoPadding"

  private fun existingKey() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    .getKey(alias, null) as? SecretKey

  fun encode(target: RemoteTarget): String {
    if (!target.isPublic) return target.entry
    val key = existingKey() ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
      init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
      generateKey()
    }
    val cipher = Cipher.getInstance(algorithm)
    cipher.init(Cipher.ENCRYPT_MODE, key)
    check(cipher.iv.size == 12)
    return prefix + Base64.encodeToString(cipher.iv + cipher.doFinal(target.entry.toByteArray(Charsets.UTF_8)), Base64.NO_WRAP)
  }

  fun read(value: String?): RemoteTarget? {
    if (value == null || value.length > 1024) return null
    if (!value.startsWith(prefix)) return RemoteTarget.onDevice(value)?.takeUnless { it.isPublic }
    return runCatching {
      val data = Base64.decode(value.substring(prefix.length), Base64.NO_WRAP)
      require(data.size > 28)
      val cipher = Cipher.getInstance(algorithm)
      cipher.init(Cipher.DECRYPT_MODE, existingKey(), GCMParameterSpec(128, data, 0, 12))
      // Preserve the Remote task and its Host return marker on expiry. The
      // Activity presents a recovery screen before making any network request.
      RemoteTarget.onDevice(String(cipher.doFinal(data, 12, data.size - 12), Charsets.UTF_8), 0)?.takeIf { it.isPublic }
    }.getOrNull()
  }
}
