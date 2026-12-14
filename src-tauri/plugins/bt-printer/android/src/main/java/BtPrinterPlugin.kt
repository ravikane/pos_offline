package com.nainglinn.btprinter

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothSocket
import android.content.Context
import android.os.Build
import android.util.Base64
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.IOException
import java.util.UUID
import java.util.concurrent.Executors

@InvokeArg
class PrintArgs {
    /** Bluetooth MAC address of a paired printer, e.g. "86:67:7A:12:34:56". */
    var address: String = ""
    /** ESC/POS bytes, base64 encoded. */
    var data: String = ""
}

/**
 * Sends raw ESC/POS bytes to a Bluetooth Classic (SPP) receipt printer that the
 * user has already paired in Android's Bluetooth settings.
 */
@TauriPlugin(
    permissions = [
        Permission(strings = [Manifest.permission.BLUETOOTH_CONNECT], alias = "bluetooth")
    ]
)
class BtPrinterPlugin(private val activity: Activity) : Plugin(activity) {
    // Standard Serial Port Profile id, used by almost every Bluetooth thermal printer.
    private val sppUuid: UUID = UUID.fromString("00001101-0000-1000-8000-00805F9B34FB")

    // One print job at a time, off the UI thread.
    private val worker = Executors.newSingleThreadExecutor()

    // BLUETOOTH_CONNECT only exists (and must be asked for) on Android 12+.
    private fun hasBluetoothPermission(): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
            getPermissionState("bluetooth") == PermissionState.GRANTED

    private fun adapter(): BluetoothAdapter? {
        val manager = activity.getSystemService(Context.BLUETOOTH_SERVICE) as BluetoothManager?
        return manager?.adapter
    }

    // ---- list_printers ------------------------------------------------------

    @Command
    fun listPrinters(invoke: Invoke) {
        if (!hasBluetoothPermission()) {
            requestPermissionForAlias("bluetooth", invoke, "listAfterPermission")
            return
        }
        doList(invoke)
    }

    @PermissionCallback
    fun listAfterPermission(invoke: Invoke) {
        if (hasBluetoothPermission()) doList(invoke)
        else invoke.reject("Allow \"Nearby devices\" for this app to use a Bluetooth printer.")
    }

    @SuppressLint("MissingPermission")
    private fun doList(invoke: Invoke) {
        val bt = adapter()
        if (bt == null) {
            invoke.reject("This device has no Bluetooth.")
            return
        }
        if (!bt.isEnabled) {
            invoke.reject("Bluetooth is off. Turn it on and try again.")
            return
        }
        val list = JSArray()
        for (device: BluetoothDevice in bt.bondedDevices) {
            val item = JSObject()
            item.put("name", device.name ?: device.address)
            item.put("address", device.address)
            list.put(item)
        }
        val result = JSObject()
        result.put("printers", list)
        invoke.resolve(result)
    }

    // ---- print --------------------------------------------------------------

    @Command
    fun print(invoke: Invoke) {
        if (!hasBluetoothPermission()) {
            requestPermissionForAlias("bluetooth", invoke, "printAfterPermission")
            return
        }
        doPrint(invoke)
    }

    @PermissionCallback
    fun printAfterPermission(invoke: Invoke) {
        if (hasBluetoothPermission()) doPrint(invoke)
        else invoke.reject("Allow \"Nearby devices\" for this app to use a Bluetooth printer.")
    }

    private fun doPrint(invoke: Invoke) {
        val args = invoke.parseArgs(PrintArgs::class.java)
        val bytes: ByteArray = try {
            Base64.decode(args.data, Base64.DEFAULT)
        } catch (e: IllegalArgumentException) {
            invoke.reject("Print data is not valid base64.")
            return
        }
        worker.execute {
            try {
                send(args.address, bytes)
                invoke.resolve()
            } catch (e: Exception) {
                invoke.reject("Could not print: ${e.message ?: e.javaClass.simpleName}")
            }
        }
    }

    @SuppressLint("MissingPermission")
    private fun send(address: String, bytes: ByteArray) {
        val bt = adapter() ?: throw IOException("This device has no Bluetooth.")
        if (!bt.isEnabled) throw IOException("Bluetooth is off.")
        if (!BluetoothAdapter.checkBluetoothAddress(address)) throw IOException("Choose a printer in Settings first.")

        val device = bt.getRemoteDevice(address)
        bt.cancelDiscovery() // discovery slows down or breaks connections

        val socket = connect(device)
        try {
            val out = socket.outputStream
            // Small chunks with short pauses so cheap printers' buffers don't overflow.
            var offset = 0
            while (offset < bytes.size) {
                val len = minOf(512, bytes.size - offset)
                out.write(bytes, offset, len)
                out.flush()
                offset += len
                Thread.sleep(15)
            }
            // Give the printer time to take the last bytes before the link closes.
            Thread.sleep(400L + bytes.size / 40)
        } finally {
            try {
                socket.close()
            } catch (_: IOException) {
            }
        }
    }

    @SuppressLint("MissingPermission")
    private fun connect(device: BluetoothDevice): BluetoothSocket {
        val secure = device.createRfcommSocketToServiceRecord(sppUuid)
        try {
            secure.connect()
            return secure
        } catch (first: IOException) {
            try {
                secure.close()
            } catch (_: IOException) {
            }
            // Some printers only accept an insecure RFCOMM connection.
            val insecure = device.createInsecureRfcommSocketToServiceRecord(sppUuid)
            try {
                insecure.connect()
                return insecure
            } catch (second: IOException) {
                try {
                    insecure.close()
                } catch (_: IOException) {
                }
                throw IOException("printer is off, out of range, or paired with another phone")
            }
        }
    }
}
