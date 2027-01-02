// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.res.AssetFileDescriptor;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;

/**
 * {@code root} holds a folder and videos of every awkward kind. It answers the URIs of a
 * DocumentsProvider without being one: that class always opens at offset zero.
 */
public final class LocalVideoTestProvider extends ContentProvider {
  private static final byte[] CONTENT = "HEADsong".getBytes(StandardCharsets.UTF_8);
  private static final String[] COLUMNS = {Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME,
    Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS};
  private static final String[] NAMES = {"offset", "short", "pipe", "virtual"};

  @Override public boolean onCreate() { return true; }

  private static void add(MatrixCursor cursor, String id) {
    boolean directory = id.equals("root") || id.equals("folder");
    cursor.addRow(new Object[] {id, directory ? "资料夹" : id + ".mp4", directory ? Document.MIME_TYPE_DIR : "video/mp4",
      directory ? null : 4L, 1_700_000_000_000L, id.equals("virtual") ? Document.FLAG_VIRTUAL_DOCUMENT : 0});
  }

  @Override public Cursor query(Uri uri, String[] p, String s, String[] a, String o) {
    String id = DocumentsContract.getDocumentId(uri);
    if (LocalVideoTestControl.state.equals("stuck")) SystemClock.sleep(1_500);
    if (LocalVideoTestControl.state.equals("offline") || id.equals("gone")) return null;
    if (!"children".equals(uri.getLastPathSegment()) || uri.getPathSegments().size() != 5) {
      MatrixCursor one = new MatrixCursor(COLUMNS);
      add(one, id);
      return one;
    }
    MatrixCursor cursor = new MatrixCursor(COLUMNS) {
      @Override public Bundle getExtras() {
        Bundle extras = new Bundle();
        extras.putBoolean(DocumentsContract.EXTRA_LOADING, LocalVideoTestControl.state.equals("loading"));
        return extras;
      }
    };
    if (id.equals("root")) {
      add(cursor, "folder");
      for (String name : NAMES) add(cursor, name);
    } else {
      for (int index = 0; index < 300; index++) add(cursor, "many-" + index);
    }
    return cursor;
  }

  @Override public AssetFileDescriptor openAssetFile(Uri uri, String mode, CancellationSignal signal)
      throws FileNotFoundException {
    String id = DocumentsContract.getDocumentId(uri);
    if (id.equals("gone") || !mode.equals("r") || LocalVideoTestControl.state.equals("broken")) throw new FileNotFoundException();
    if (LocalVideoTestControl.state.equals("hang")) {
      long end = SystemClock.uptimeMillis() + 10_000;
      while (SystemClock.uptimeMillis() < end) {
        if (signal != null) signal.throwIfCanceled();
        SystemClock.sleep(20);
      }
    }
    if (LocalVideoTestControl.state.equals("deaf")) SystemClock.sleep(1_000);
    try {
      if (id.equals("pipe")) {
        ParcelFileDescriptor[] ends = ParcelFileDescriptor.createPipe();
        try (OutputStream out = new ParcelFileDescriptor.AutoCloseOutputStream(ends[1])) { out.write(CONTENT); }
        return new AssetFileDescriptor(ends[0], 0, AssetFileDescriptor.UNKNOWN_LENGTH);
      }
      File fixture = new File(getContext().getCacheDir(), "video-fixture");
      if (!fixture.exists()) {
        try (OutputStream out = new FileOutputStream(fixture)) { out.write(CONTENT); }
      }
      ParcelFileDescriptor file = ParcelFileDescriptor.open(fixture, ParcelFileDescriptor.MODE_READ_ONLY);
      if (id.equals("offset")) return new AssetFileDescriptor(file, 4, 4);
      if (id.equals("short")) return new AssetFileDescriptor(file, 4, 400);
      return new AssetFileDescriptor(file, 0, AssetFileDescriptor.UNKNOWN_LENGTH);
    } catch (IOException error) {
      throw (FileNotFoundException) new FileNotFoundException().initCause(error);
    }
  }

  /** Reading takes this way; without it the platform drops the signal, unlike a DocumentsProvider. */
  @Override public AssetFileDescriptor openTypedAssetFile(Uri uri, String filter, Bundle options, CancellationSignal signal)
      throws FileNotFoundException {
    return openAssetFile(uri, "r", signal);
  }
  @Override public AssetFileDescriptor openAssetFile(Uri uri, String mode) throws FileNotFoundException {
    return openAssetFile(uri, mode, null);
  }
  @Override public String getType(Uri uri) { return "video/mp4"; }
  @Override public Uri insert(Uri uri, ContentValues values) { return null; }
  @Override public int delete(Uri uri, String s, String[] a) { return 0; }
  @Override public int update(Uri uri, ContentValues values, String s, String[] a) { return 0; }
}
