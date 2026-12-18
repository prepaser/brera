//go:build windows

package launcher

import (
	"context"
	"errors"
	"fmt"
	"os"
	"runtime"
	"unsafe"

	"golang.org/x/sys/windows"
)

func lockMutation(ctx context.Context, root *os.Root) (func(), error) {
	directory, err := root.Open(".")
	if err != nil {
		return nil, err
	}
	var info windows.ByHandleFileInformation
	err = windows.GetFileInformationByHandle(windows.Handle(directory.Fd()), &info)
	_ = directory.Close()
	if err != nil {
		return nil, err
	}
	descriptor, err := windows.SecurityDescriptorFromString("D:(A;;0x00100001;;;WD)")
	if err != nil {
		return nil, err
	}
	attributes := windows.SecurityAttributes{
		Length:             uint32(unsafe.Sizeof(windows.SecurityAttributes{})),
		SecurityDescriptor: descriptor,
	}
	global, err := createMutationMutex(`Global\Brera.Launcher.Mutations`, &attributes)
	runtime.KeepAlive(descriptor)
	if err != nil {
		return nil, err
	}
	mutex, err := createMutationMutex(fmt.Sprintf(`Global\Brera.Launcher.%08x.%08x%08x`, info.VolumeSerialNumber, info.FileIndexHigh, info.FileIndexLow), nil)
	if err != nil {
		_ = windows.CloseHandle(global)
		return nil, err
	}
	// Windows mutex ownership belongs to the acquiring OS thread.
	runtime.LockOSThread()
	if err := waitMutationMutex(ctx, global); err != nil {
		_ = windows.CloseHandle(mutex)
		_ = windows.CloseHandle(global)
		runtime.UnlockOSThread()
		return nil, err
	}
	if err := waitMutationMutex(ctx, mutex); err != nil {
		_ = windows.ReleaseMutex(global)
		_ = windows.CloseHandle(mutex)
		_ = windows.CloseHandle(global)
		runtime.UnlockOSThread()
		return nil, err
	}
	return func() {
		_ = windows.ReleaseMutex(mutex)
		_ = windows.ReleaseMutex(global)
		_ = windows.CloseHandle(mutex)
		_ = windows.CloseHandle(global)
		runtime.UnlockOSThread()
	}, nil
}

func createMutationMutex(value string, attributes *windows.SecurityAttributes) (windows.Handle, error) {
	name, err := windows.UTF16PtrFromString(value)
	if err != nil {
		return 0, err
	}
	var mutex windows.Handle
	if attributes == nil {
		mutex, err = windows.CreateMutex(nil, false, name)
	} else {
		mutex, err = windows.CreateMutexEx(attributes, name, 0, windows.SYNCHRONIZE|windows.MUTEX_MODIFY_STATE)
	}
	if err != nil && !(mutex != 0 && errors.Is(err, windows.ERROR_ALREADY_EXISTS)) {
		if mutex != 0 {
			_ = windows.CloseHandle(mutex)
		}
		return 0, err
	}
	return mutex, nil
}

func waitMutationMutex(ctx context.Context, mutex windows.Handle) error {
	for {
		if err := ctx.Err(); err != nil {
			return err
		}
		result, err := windows.WaitForSingleObject(mutex, 10)
		if err != nil {
			return err
		}
		if result == windows.WAIT_OBJECT_0 || result == windows.WAIT_ABANDONED {
			return nil
		}
		if result != uint32(windows.WAIT_TIMEOUT) {
			return fmt.Errorf("unexpected mutex status %d", result)
		}
	}
}
