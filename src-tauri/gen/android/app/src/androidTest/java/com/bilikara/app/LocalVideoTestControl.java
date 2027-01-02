// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;

/**
 * Lets a test change what {@link LocalVideoTestProvider} answers and hand out its grants.
 * Java, because the test package runs here on its own, without the Kotlin library of the App.
 */
public final class LocalVideoTestControl extends ContentProvider {
  static volatile String state = "";

  @Override public boolean onCreate() { return true; }

  @Override public Bundle call(String method, String arg, Bundle extras) {
    Context context = getContext();
    int flags = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION;
    switch (method) {
      case "grant":
        if (extras.getBoolean("tree")) flags |= Intent.FLAG_GRANT_PREFIX_URI_PERMISSION;
        context.grantUriPermission(extras.getString("to"), Uri.parse(arg), flags);
        break;
      case "revoke":
        context.revokeUriPermission(Uri.parse(arg), flags);
        break;
      case "state":
        state = arg == null ? "" : arg;
        break;
      default:
        throw new IllegalArgumentException(method);
    }
    return Bundle.EMPTY;
  }

  @Override public Cursor query(Uri uri, String[] p, String s, String[] a, String o) { return null; }
  @Override public String getType(Uri uri) { return null; }
  @Override public Uri insert(Uri uri, ContentValues values) { return null; }
  @Override public int delete(Uri uri, String s, String[] a) { return 0; }
  @Override public int update(Uri uri, ContentValues values, String s, String[] a) { return 0; }
}
