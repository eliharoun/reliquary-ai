// Test-only Apple silicon observer. Keep one task name right throughout
// the trial so a later process with the same PID cannot supply the peak.
import Darwin

func report(_ task: mach_port_t, _ pid: pid_t) {
    var current: pid_t = 0
    guard pid_for_task(task, &current) == KERN_SUCCESS, current == pid else { exit(3) }
    var info = mach_task_basic_info_data_t()
    let words = MemoryLayout<mach_task_basic_info_data_t>.size / MemoryLayout<integer_t>.size
    var count = mach_msg_type_number_t(words)
    let status = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: words) {
            task_info(task, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
        }
    }
    guard status == KERN_SUCCESS, count == words, info.resident_size > 0,
          info.resident_size_max >= info.resident_size else { exit(4) }
    var process = proc_bsdinfo()
    let bytes = Int32(MemoryLayout<proc_bsdinfo>.size)
    guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &process, bytes) == bytes,
          process.pbi_pid == UInt32(pid), process.pbi_start_tvsec > 0,
          process.pbi_start_tvusec < 1_000_000,
          pid_for_task(task, &current) == KERN_SUCCESS, current == pid else { exit(6) }
    print(info.resident_size, info.resident_size_max, process.pbi_start_tvsec, process.pbi_start_tvusec)
    fflush(stdout)
}

func observe(_ pid: pid_t) {
    var task = mach_port_t(MACH_PORT_NULL)
    guard task_name_for_pid(mach_task_self_, pid, &task) == KERN_SUCCESS,
          task != MACH_PORT_NULL else { exit(2) }
    defer { mach_port_deallocate(mach_task_self_, task) }
    report(task, pid)
    guard getchar() == 10 else { exit(5) }
    report(task, pid)
}

guard CommandLine.arguments.count == 2, let value = CommandLine.arguments.last,
      let pid = pid_t(value), pid > 1 else { exit(1) }
observe(pid)
