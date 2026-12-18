package main

func ownerIdentityStatus(value owner) (bool, bool) {
	if scope := processScope(); value.Scope != "" && scope != "" && value.Scope != scope {
		return false, false
	}
	if alive, known := processIdentityStatus(value.HelperPID, value.HelperStartTime); alive || !known {
		return alive, known
	}
	if alive, known := processIdentityStatus(value.CommandPID, value.CommandStartTime); alive || !known {
		return alive, known
	}
	return processIdentityStatus(value.PID, value.StartTime)
}

func processIdentityStatus(pid int, expectedStart string) (bool, bool) {
	alive, known := ownerAlive(pid)
	if !known || !alive {
		return alive, known
	}
	if expectedStart == "" {
		return false, false
	}
	actual := processStartTime(pid)
	if actual == "" {
		return false, false
	}
	return actual == expectedStart, true
}
